use brick_core::buffer::{BufferManager, TextBuffer};
use brick_core::bus::EventCommandBus;
use brick_sdk::{BrickError, BrickEvent, BufferId, Position, TextEdit};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[test]
fn buffer_lifecycle_open_get_save_close_and_dirty_state() {
    let bus = Arc::new(EventCommandBus::new());
    let events: Arc<Mutex<Vec<BrickEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    bus.subscribe(
        "test-listener",
        "buffer:*",
        Arc::new(move |ev| {
            events_clone.lock().unwrap().push(ev.clone());
            Ok(())
        }),
    )
    .unwrap();

    let mgr = BufferManager::with_bus(Arc::clone(&bus));
    let id = mgr.create_untitled("hello").unwrap();

    let snap = mgr.get(id).unwrap();
    assert_eq!(snap.id, id);
    assert_eq!(snap.content, "hello");
    assert_eq!(snap.path, None);
    assert_eq!(snap.version, 1);
    assert!(!snap.is_dirty);
    assert_eq!(mgr.active_buffer_id(), Some(id));

    let v2 = mgr
        .apply_edit(
            id,
            TextEdit::Insert {
                offset: 5,
                text: " world".into(),
            },
        )
        .unwrap();
    assert_eq!(v2, 2);
    let snap = mgr.get(id).unwrap();
    assert_eq!(snap.content, "hello world");
    assert!(snap.is_dirty);

    let new_path = PathBuf::from("/tmp/example.txt");
    let v_saved = mgr.save(id, Some(new_path.clone())).unwrap();
    assert_eq!(v_saved, 2);
    let snap = mgr.get(id).unwrap();
    assert!(!snap.is_dirty);
    assert_eq!(snap.path.as_ref(), Some(&new_path));

    mgr.close(id).unwrap();
    assert!(matches!(mgr.get(id), Err(BrickError::NotFound(_))));
    assert_eq!(mgr.active_buffer_id(), None);

    let recorded = events.lock().unwrap();
    let topics: Vec<&str> = recorded.iter().map(|e| e.topic.as_str()).collect();
    assert_eq!(
        topics,
        vec![
            "buffer:opened",
            "buffer:changed",
            "buffer:saved",
            "buffer:closed"
        ]
    );
    assert_eq!(recorded[0].payload["buffer_id"], id.as_u64());
    assert_eq!(recorded[1].payload["is_dirty"], true);
    assert_eq!(recorded[2].payload["path"], "/tmp/example.txt");
}

#[test]
fn utf8_safe_edits_and_boundary_errors() {
    let mut buf = TextBuffer::new(BufferId::new(1), None, "a🦀b");
    // 'a' = 0..1, '🦀' = 1..5, 'b' = 5..6
    assert!(matches!(
        buf.insert(2, "x"),
        Err(BrickError::InvalidUtf8Boundary { offset: 2 })
    ));
    assert!(matches!(
        buf.delete(1, 3),
        Err(BrickError::InvalidUtf8Boundary { offset: 3 })
    ));
    assert!(matches!(
        buf.replace(2, 5, "y"),
        Err(BrickError::InvalidUtf8Boundary { offset: 2 })
    ));
    assert!(matches!(buf.insert(99, "x"), Err(BrickError::InvalidInput(_))));
    assert!(matches!(buf.delete(4, 2), Err(BrickError::InvalidInput(_))));

    // Content must remain completely untouched after rejected edits
    assert_eq!(buf.content(), "a🦀b");
    assert_eq!(buf.version(), 1);
    assert!(!buf.is_dirty());

    // Valid UTF-8 char-boundary replace
    buf.replace(1, 5, "🚀").unwrap();
    assert_eq!(buf.content(), "a🚀b");
    assert_eq!(buf.version(), 2);
    assert!(buf.is_dirty());
}

#[test]
fn undo_redo_stack_and_dirty_flag_tracking() {
    let mut buf = TextBuffer::new(BufferId::new(1), None, "one");
    assert!(!buf.undo().unwrap());
    assert!(!buf.redo().unwrap());

    buf.insert(3, " two").unwrap();
    assert_eq!(buf.content(), "one two");
    assert!(buf.is_dirty());

    buf.insert(7, " three").unwrap();
    assert_eq!(buf.content(), "one two three");

    // Undo once -> "one two" (still dirty relative to initial saved state "one")
    assert!(buf.undo().unwrap());
    assert_eq!(buf.content(), "one two");
    assert!(buf.is_dirty());

    // Undo twice -> back to initial saved revision "one" -> clean!
    assert!(buf.undo().unwrap());
    assert_eq!(buf.content(), "one");
    assert!(!buf.is_dirty());

    // Redo -> "one two" (dirty again)
    assert!(buf.redo().unwrap());
    assert_eq!(buf.content(), "one two");
    assert!(buf.is_dirty());

    // Save at "one two"
    buf.mark_saved(None);
    assert!(!buf.is_dirty());

    // Undo back to "one" -> dirty because saved state was "one two"
    assert!(buf.undo().unwrap());
    assert_eq!(buf.content(), "one");
    assert!(buf.is_dirty());

    // New edit clears redo stack; "one two" is no longer reachable via undo/redo
    buf.insert(3, " four").unwrap();
    assert!(!buf.redo().unwrap());
    assert!(buf.undo().unwrap());
    assert_eq!(buf.content(), "one");
    assert!(buf.is_dirty());
}

#[test]
fn line_column_mapping_handles_lf_crlf_and_multibyte_chars() {
    let mut buf = TextBuffer::new(BufferId::new(1), None, "hi\r\na🦀b\nend");
    assert_eq!(buf.line_count(), 3);

    // Line 1: "a🦀b", col 2 is right after '🦀' (byte offset 4 + 1 + 4 = 9)
    let off = buf.position_to_offset(Position::new(1, 2)).unwrap();
    assert_eq!(off, 9);
    assert_eq!(buf.offset_to_position(off).unwrap(), Position::new(1, 2));

    // Insert at (line=1, col=2)
    buf.apply_edit(TextEdit::InsertAt {
        line: 1,
        column: 2,
        text: "!".into(),
    })
    .unwrap();
    assert_eq!(buf.content(), "hi\r\na🦀!b\nend");

    // Out-of-bounds line/col errors
    assert!(matches!(
        buf.position_to_offset(Position::new(10, 0)),
        Err(BrickError::InvalidInput(_))
    ));
    assert!(matches!(
        buf.position_to_offset(Position::new(0, 5)),
        Err(BrickError::InvalidInput(_))
    ));
}

#[test]
fn buffer_manager_list_returns_snapshots_ordered_by_id() {
    let mgr = BufferManager::new();
    let id1 = mgr.create_untitled("first").unwrap();
    let id2 = mgr.create_untitled("second").unwrap();
    let id3 = mgr.create_untitled("third").unwrap();
    mgr.apply_edit(
        id2,
        TextEdit::Insert {
            offset: 6,
            text: "!".into(),
        },
    )
    .unwrap();

    let list = mgr.list();
    let ids: Vec<BufferId> = list.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![id1, id2, id3]);
    assert_eq!(list[0].content, "first");
    assert!(!list[0].is_dirty);
    assert_eq!(list[1].content, "second!");
    assert!(list[1].is_dirty);
    assert_eq!(list[2].content, "third");
}

#[test]
fn buffer_manager_revert_reloads_disk_as_single_undoable_edit_and_resets_dirty() {
    let dir = std::env::temp_dir().join(format!("brickide-revert-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file_path = dir.join("sample.txt");
    std::fs::write(&file_path, "on-disk").unwrap();

    let bus = Arc::new(EventCommandBus::new());
    let events: Arc<Mutex<Vec<BrickEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    bus.subscribe(
        "test-listener",
        "buffer:*",
        Arc::new(move |ev| {
            events_clone.lock().unwrap().push(ev.clone());
            Ok(())
        }),
    )
    .unwrap();

    let mgr = BufferManager::with_bus(Arc::clone(&bus));
    let id = mgr.open_file(&file_path).unwrap();

    // Edit in memory
    mgr.apply_edit(
        id,
        TextEdit::Insert {
            offset: 7,
            text: " edited".into(),
        },
    )
    .unwrap();
    assert!(mgr.get(id).unwrap().is_dirty);

    // Revert should re-read from disk, reset dirty, bump version, and emit buffer:changed + buffer:reverted
    let v_reverted = mgr.revert(id).unwrap();
    let snap = mgr.get(id).unwrap();
    assert_eq!(snap.content, "on-disk");
    assert!(!snap.is_dirty);
    assert_eq!(snap.version, v_reverted);
    assert!(v_reverted > 2);

    // Undo should restore the edited state
    assert!(mgr.undo(id).unwrap());
    assert_eq!(mgr.get(id).unwrap().content, "on-disk edited");

    {
        let recorded = events.lock().unwrap();
        let reverted_ev = recorded
            .iter()
            .find(|e| e.topic == "buffer:reverted")
            .expect("expected buffer:reverted event");
        assert_eq!(reverted_ev.payload["buffer_id"], id.as_u64());
        assert_eq!(
            reverted_ev.payload["path"],
            file_path.to_string_lossy().as_ref()
        );
    }

    // Revert on untitled buffer must error with InvalidInput
    let untitled = mgr.create_untitled("scratch").unwrap();
    assert!(matches!(
        mgr.revert(untitled),
        Err(BrickError::InvalidInput(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}
