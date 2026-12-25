use brick_core::bus::{CommandInfo, EventCommandBus};
use brick_sdk::BrickError;
use serde_json::json;
use std::sync::{Arc, Mutex};

#[test]
fn exact_and_wildcard_subscriptions_deliver_events_with_sequence() {
    let bus = EventCommandBus::new();
    let exact_hits = Arc::new(Mutex::new(Vec::new()));
    let prefix_hits = Arc::new(Mutex::new(Vec::new()));
    let star_hits = Arc::new(Mutex::new(Vec::new()));

    let exact_c = Arc::clone(&exact_hits);
    bus.subscribe(
        "brick-a",
        "buffer:opened",
        Arc::new(move |ev| {
            exact_c.lock().unwrap().push((ev.topic.clone(), ev.sequence));
            Ok(())
        }),
    )
    .unwrap();

    let prefix_c = Arc::clone(&prefix_hits);
    bus.subscribe(
        "brick-b",
        "buffer:*",
        Arc::new(move |ev| {
            prefix_c.lock().unwrap().push(ev.topic.clone());
            Ok(())
        }),
    )
    .unwrap();

    let star_c = Arc::clone(&star_hits);
    bus.subscribe(
        "brick-c",
        "*",
        Arc::new(move |ev| {
            star_c.lock().unwrap().push(ev.topic.clone());
            Ok(())
        }),
    )
    .unwrap();

    let seq1 = bus.publish("core", "buffer:opened", json!({"id": 1})).unwrap();
    let seq2 = bus.publish("core", "buffer:saved", json!({"id": 1})).unwrap();
    let seq3 = bus.publish("core", "ui:slot_refresh", json!({})).unwrap();

    assert_eq!(seq1, 1);
    assert_eq!(seq2, 2);
    assert_eq!(seq3, 3);

    assert_eq!(*exact_hits.lock().unwrap(), vec![("buffer:opened".into(), 1)]);
    assert_eq!(
        *prefix_hits.lock().unwrap(),
        vec!["buffer:opened", "buffer:saved"]
    );
    assert_eq!(
        *star_hits.lock().unwrap(),
        vec!["buffer:opened", "buffer:saved", "ui:slot_refresh"]
    );
}

#[test]
fn command_registration_duplicate_rejection_and_dispatch() {
    let bus = EventCommandBus::new();
    bus.register_command(
        "@official/word-counter",
        "word_counter.count",
        Arc::new(|_cmd, payload| {
            let text = payload["text"].as_str().unwrap_or("");
            let words = text.split_whitespace().count();
            Ok(json!({ "words": words }))
        }),
    )
    .unwrap();

    let dup = bus.register_command(
        "@community/other",
        "word_counter.count",
        Arc::new(|_, _| Ok(json!(null))),
    );
    assert!(matches!(dup, Err(BrickError::AlreadyExists(_))));

    let result = bus
        .dispatch_command("word_counter.count", json!({ "text": "hello brick ide" }))
        .unwrap();
    assert_eq!(result, json!({ "words": 3 }));

    let missing = bus.dispatch_command("missing.cmd", json!({}));
    assert!(matches!(missing, Err(BrickError::NotFound(_))));
}

#[test]
fn reentrant_event_depth_guard_prevents_infinite_loops() {
    let bus = Arc::new(EventCommandBus::with_max_depth(4));
    let bus_clone = Arc::clone(&bus);

    bus.subscribe(
        "@test/looper",
        "loop:ping",
        Arc::new(move |ev| {
            bus_clone.publish("@test/looper", "loop:ping", ev.payload.clone())?;
            Ok(())
        }),
    )
    .unwrap();

    let err = bus.publish("core", "loop:ping", json!({})).unwrap_err();
    assert_eq!(err, BrickError::EventLoopLimitExceeded { max_depth: 4 });
}

#[test]
fn cleanup_on_unload_removes_subscriptions_and_commands() {
    let bus = EventCommandBus::new();
    let calls = Arc::new(Mutex::new(0usize));
    let calls_c = Arc::clone(&calls);

    bus.subscribe(
        "@test/temp",
        "buffer:*",
        Arc::new(move |_| {
            *calls_c.lock().unwrap() += 1;
            Ok(())
        }),
    )
    .unwrap();
    bus.register_command(
        "@test/temp",
        "temp.ping",
        Arc::new(|_, _| Ok(json!("pong"))),
    )
    .unwrap();

    assert_eq!(bus.subscription_count(), 1);
    assert_eq!(bus.command_count(), 1);

    bus.remove_brick("@test/temp");

    assert_eq!(bus.subscription_count(), 0);
    assert_eq!(bus.command_count(), 0);
    bus.publish("core", "buffer:opened", json!({})).unwrap();
    assert_eq!(*calls.lock().unwrap(), 0);
    assert!(matches!(
        bus.dispatch_command("temp.ping", json!({})),
        Err(BrickError::NotFound(_))
    ));
}

#[test]
fn registered_commands_returns_sorted_unique_owners_across_unload_cycles() {
    let bus = EventCommandBus::new();
    bus.register_command("core", "core.save_file", Arc::new(|_, _| Ok(json!({}))))
        .unwrap();
    bus.register_command("@test/b", "b.cmd", Arc::new(|_, _| Ok(json!({}))))
        .unwrap();
    bus.register_command("@test/a", "a.cmd", Arc::new(|_, _| Ok(json!({}))))
        .unwrap();

    assert_eq!(
        bus.registered_commands(),
        vec![
            CommandInfo {
                command: "a.cmd".into(),
                owner: "@test/a".into()
            },
            CommandInfo {
                command: "b.cmd".into(),
                owner: "@test/b".into()
            },
            CommandInfo {
                command: "core.save_file".into(),
                owner: "core".into()
            },
        ]
    );

    bus.remove_brick("@test/a");
    assert_eq!(
        bus.registered_commands(),
        vec![
            CommandInfo {
                command: "b.cmd".into(),
                owner: "@test/b".into()
            },
            CommandInfo {
                command: "core.save_file".into(),
                owner: "core".into()
            },
        ]
    );
}

#[test]
fn dispatch_command_async_publishes_accepted_progress_completed_and_dedupes() {
    let bus = EventCommandBus::new();
    bus.register_command(
        "@test/worker",
        "worker.run",
        Arc::new(|_cmd, _payload| Ok(json!({ "started": true }))),
    )
    .unwrap();

    // Unregistered command fails synchronously
    let missing = bus.dispatch_command_async("missing.cmd", json!({}));
    assert!(matches!(missing, Err(BrickError::NotFound(_))));

    let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    bus.subscribe(
        "watch",
        "command:*",
        Arc::new(move |ev| {
            events_c
                .lock()
                .unwrap()
                .push((ev.topic.clone(), ev.payload.clone()));
            Ok(())
        }),
    )
    .unwrap();

    let req_id = bus.dispatch_command_async("worker.run", json!({ "x": 1 })).unwrap();
    assert!(req_id > 0);
    assert_eq!(bus.pending_async_count(), 1);

    // Progress
    bus.publish(
        "@test/worker",
        "command:progress",
        json!({ "request_id": req_id, "stage": "running", "percent": 50 }),
    )
    .unwrap();

    // Completed
    bus.publish(
        "@test/worker",
        "command:completed",
        json!({ "request_id": req_id, "ok": true, "value": { "done": 1 } }),
    )
    .unwrap();
    assert_eq!(bus.pending_async_count(), 0);

    // Duplicate completed is ignored (idempotent close)
    bus.publish(
        "@test/worker",
        "command:completed",
        json!({ "request_id": req_id, "ok": true, "value": { "done": 2 } }),
    )
    .unwrap();

    let evs = events.lock().unwrap();
    assert_eq!(evs.len(), 3);
    assert_eq!(evs[0].0, "command:accepted");
    assert_eq!(evs[0].1["request_id"], json!(req_id));
    assert_eq!(evs[0].1["command"], json!("worker.run"));
    assert_eq!(evs[1].0, "command:progress");
    assert_eq!(evs[1].1["stage"], json!("running"));
    assert_eq!(evs[2].0, "command:completed");
    assert_eq!(evs[2].1["ok"], json!(true));
    assert_eq!(evs[2].1["value"]["done"], json!(1));
}

#[test]
fn dispatch_command_async_expires_stale_requests_with_timeout() {
    let bus = EventCommandBus::new();
    bus.register_command(
        "@test/worker",
        "worker.slow",
        Arc::new(|_cmd, _payload| Ok(json!({}))),
    )
    .unwrap();

    let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    bus.subscribe(
        "watch",
        "command:completed",
        Arc::new(move |ev| {
            events_c
                .lock()
                .unwrap()
                .push((ev.topic.clone(), ev.payload.clone()));
            Ok(())
        }),
    )
    .unwrap();

    let req_id = bus.dispatch_command_async("worker.slow", json!({})).unwrap();
    assert_eq!(bus.pending_async_count(), 1);

    // Expire with 0s max_age for deterministic testing
    let expired = bus.expire_pending_async(std::time::Duration::from_secs(0));
    assert_eq!(expired, 1);
    assert_eq!(bus.pending_async_count(), 0);

    let evs = events.lock().unwrap();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].1["request_id"], json!(req_id));
    assert_eq!(evs[0].1["ok"], json!(false));
    assert_eq!(evs[0].1["error"], json!("timeout"));
}
