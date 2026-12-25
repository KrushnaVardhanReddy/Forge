use crate::bus::EventCommandBus;
use brick_sdk::{BrickError, HtmlFragment, UiSlot};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Callback invoked by [`SlotManager`] to render a Brick's HTML fragment for a slot.
pub type SlotRenderer =
    Arc<dyn Fn(UiSlot) -> Result<Option<HtmlFragment>, BrickError> + Send + Sync>;

/// Metadata describing a Brick mounted in a UI slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotInfo {
    pub brick_id: String,
    pub slot: UiSlot,
    pub priority: i32,
    pub title: Option<String>,
}

#[derive(Clone)]
struct SlotEntry {
    info: SlotInfo,
    renderer: SlotRenderer,
    trusted: bool,
}

#[derive(Default)]
struct SlotState {
    entries: Vec<SlotEntry>,
    active_brick_id: Option<String>,
}

/// Manages UI layout slots where Bricks mount and render HTMX + Alpine.js fragments.
pub struct SlotManager {
    slots: RwLock<HashMap<UiSlot, SlotState>>,
    overrides: RwLock<HashMap<String, UiSlot>>,
    default_slots: RwLock<HashMap<String, UiSlot>>,
    bus: Option<Arc<EventCommandBus>>,
}

impl Default for SlotManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotManager {
    /// Creates a standalone `SlotManager` without an attached Event Bus.
    pub fn new() -> Self {
        Self {
            slots: RwLock::new(HashMap::new()),
            overrides: RwLock::new(HashMap::new()),
            default_slots: RwLock::new(HashMap::new()),
            bus: None,
        }
    }

    /// Creates a `SlotManager` wired to emit slot lifecycle events onto `bus`.
    pub fn with_bus(bus: Arc<EventCommandBus>) -> Self {
        Self {
            slots: RwLock::new(HashMap::new()),
            overrides: RwLock::new(HashMap::new()),
            default_slots: RwLock::new(HashMap::new()),
            bus: Some(bus),
        }
    }

    /// Mounts a Brick into `slot`, sorting entries by `(priority, brick_id)`.
    pub fn mount(
        &self,
        brick_id: &str,
        slot: UiSlot,
        priority: i32,
        title: Option<String>,
        renderer: SlotRenderer,
    ) -> Result<(), BrickError> {
        self.mount_with_trust(brick_id, slot, priority, title, renderer, false)
    }

    /// Mounts a trusted JS-island Brick into `slot` (exempt from HTML sanitization).
    pub fn mount_trusted(
        &self,
        brick_id: &str,
        slot: UiSlot,
        priority: i32,
        title: Option<String>,
        renderer: SlotRenderer,
    ) -> Result<(), BrickError> {
        self.mount_with_trust(brick_id, slot, priority, title, renderer, true)
    }

    fn mount_with_trust(
        &self,
        brick_id: &str,
        slot: UiSlot,
        priority: i32,
        title: Option<String>,
        renderer: SlotRenderer,
        trusted: bool,
    ) -> Result<(), BrickError> {
        {
            let mut slots = self.slots.write().expect("slots lock poisoned");
            let state = slots.entry(slot).or_default();

            if state.entries.iter().any(|e| e.info.brick_id == brick_id) {
                return Err(BrickError::AlreadyExists(format!(
                    "brick '{brick_id}' is already mounted in slot {slot:?}"
                )));
            }

            state.entries.push(SlotEntry {
                info: SlotInfo {
                    brick_id: brick_id.to_string(),
                    slot,
                    priority,
                    title,
                },
                renderer,
                trusted,
            });

            sort_slot_entries(&mut state.entries);

            if state.active_brick_id.is_none() {
                state.active_brick_id = Some(brick_id.to_string());
            }
        }

        self.default_slots
            .write()
            .expect("default_slots lock poisoned")
            .entry(brick_id.to_string())
            .or_insert(slot);

        Ok(())
    }

    /// Records the manifest default slot for `brick_id`.
    pub(crate) fn set_default_slot(&self, brick_id: &str, default_slot: UiSlot) {
        self.default_slots
            .write()
            .expect("default_slots lock poisoned")
            .insert(brick_id.to_string(), default_slot);
    }

    /// Returns the manifest default slot recorded for `brick_id`, if any.
    pub fn default_slot(&self, brick_id: &str) -> Option<UiSlot> {
        self.default_slots
            .read()
            .expect("default_slots lock poisoned")
            .get(brick_id)
            .copied()
    }

    /// Resolves the effective slot for `brick_id`, preferring any user override over `default_slot`.
    pub fn effective_slot(&self, brick_id: &str, default_slot: UiSlot) -> UiSlot {
        self.overrides
            .read()
            .expect("overrides lock poisoned")
            .get(brick_id)
            .copied()
            .unwrap_or(default_slot)
    }

    /// Returns the active user slot override for `brick_id`, if configured.
    pub fn slot_override(&self, brick_id: &str) -> Option<UiSlot> {
        self.overrides
            .read()
            .expect("overrides lock poisoned")
            .get(brick_id)
            .copied()
    }

    /// Returns a snapshot of all user slot overrides keyed by Brick ID.
    pub fn slot_overrides(&self) -> HashMap<String, UiSlot> {
        self.overrides
            .read()
            .expect("overrides lock poisoned")
            .clone()
    }

    /// Returns the `UiSlot` where `brick_id` is currently mounted, if any.
    pub fn brick_slot(&self, brick_id: &str) -> Option<UiSlot> {
        let slots = self.slots.read().expect("slots lock poisoned");
        slots.iter().find_map(|(slot, state)| {
            state
                .entries
                .iter()
                .any(|e| e.info.brick_id == brick_id)
                .then_some(*slot)
        })
    }

    /// Overrides the target slot for `brick_id`, moving a mounted Brick immediately and emitting events.
    pub fn set_brick_slot(&self, brick_id: &str, new_slot: UiSlot) -> Result<(), BrickError> {
        self.overrides
            .write()
            .expect("overrides lock poisoned")
            .insert(brick_id.to_string(), new_slot);

        if let Some(previous_slot) = self.move_mounted_entry(brick_id, new_slot) {
            self.emit_slot_changed(brick_id, previous_slot, new_slot)?;
        }
        Ok(())
    }

    /// Clears any user slot override for `brick_id`, returning a mounted Brick to its default slot.
    pub fn clear_brick_slot(&self, brick_id: &str) -> Result<(), BrickError> {
        self.overrides
            .write()
            .expect("overrides lock poisoned")
            .remove(brick_id);

        if let Some(default_slot) = self.default_slot(brick_id) {
            if let Some(previous_slot) = self.move_mounted_entry(brick_id, default_slot) {
                self.emit_slot_changed(brick_id, previous_slot, default_slot)?;
            }
        }
        Ok(())
    }

    fn move_mounted_entry(&self, brick_id: &str, new_slot: UiSlot) -> Option<UiSlot> {
        let mut slots = self.slots.write().expect("slots lock poisoned");
        let previous_slot = slots.iter().find_map(|(slot, state)| {
            state
                .entries
                .iter()
                .any(|e| e.info.brick_id == brick_id)
                .then_some(*slot)
        })?;

        if previous_slot == new_slot {
            return None;
        }

        let mut moved_entry = None;
        if let Some(prev_state) = slots.get_mut(&previous_slot) {
            if let Some(idx) = prev_state
                .entries
                .iter()
                .position(|e| e.info.brick_id == brick_id)
            {
                moved_entry = Some(prev_state.entries.remove(idx));
            }
            if prev_state.active_brick_id.as_deref() == Some(brick_id) {
                prev_state.active_brick_id =
                    prev_state.entries.first().map(|e| e.info.brick_id.clone());
            }
        }

        if let Some(mut entry) = moved_entry {
            entry.info.slot = new_slot;
            let next_state = slots.entry(new_slot).or_default();
            next_state.entries.push(entry);
            sort_slot_entries(&mut next_state.entries);
            if next_state.active_brick_id.is_none() {
                next_state.active_brick_id = Some(brick_id.to_string());
            }
            return Some(previous_slot);
        }

        None
    }

    fn emit_slot_changed(
        &self,
        brick_id: &str,
        previous_slot: UiSlot,
        new_slot: UiSlot,
    ) -> Result<(), BrickError> {
        if let Some(bus) = &self.bus {
            bus.publish(
                "core",
                "brick:slot_changed",
                json!({
                    "brick_id": brick_id,
                    "previous_slot": previous_slot,
                    "new_slot": new_slot,
                }),
            )?;
        }
        self.request_refresh(previous_slot, Some(brick_id))?;
        self.request_refresh(new_slot, Some(brick_id))?;
        Ok(())
    }

    /// Returns ordered slot entry metadata for `slot`.
    pub fn entries(&self, slot: UiSlot) -> Vec<SlotInfo> {
        let slots = self.slots.read().expect("slots lock poisoned");
        slots
            .get(&slot)
            .map(|s| s.entries.iter().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    /// Returns the currently active Brick ID for `slot`, if any.
    pub fn active_brick(&self, slot: UiSlot) -> Option<String> {
        self.slots
            .read()
            .expect("slots lock poisoned")
            .get(&slot)
            .and_then(|s| s.active_brick_id.clone())
    }

    /// Sets the active Brick for `slot` and emits `ui:slot_activated`.
    pub fn set_active(&self, slot: UiSlot, brick_id: &str) -> Result<(), BrickError> {
        {
            let mut slots = self.slots.write().expect("slots lock poisoned");
            let state = slots.get_mut(&slot).ok_or_else(|| {
                BrickError::NotFound(format!("brick '{brick_id}' is not mounted in {slot:?}"))
            })?;
            if !state.entries.iter().any(|e| e.info.brick_id == brick_id) {
                return Err(BrickError::NotFound(format!(
                    "brick '{brick_id}' is not mounted in {slot:?}"
                )));
            }
            state.active_brick_id = Some(brick_id.to_string());
        }

        if let Some(bus) = &self.bus {
            bus.publish(
                "core",
                "ui:slot_activated",
                json!({
                    "slot": slot,
                    "brick_id": brick_id,
                }),
            )?;
        }
        Ok(())
    }

    /// Renders a single Brick's fragment for `slot` wrapped in its isolated `#brick-<id>` container.
    pub fn render_brick(
        &self,
        slot: UiSlot,
        brick_id: &str,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        let (renderer, trusted) = {
            let slots = self.slots.read().expect("slots lock poisoned");
            slots
                .get(&slot)
                .and_then(|s| s.entries.iter().find(|e| e.info.brick_id == brick_id))
                .map(|e| (Arc::clone(&e.renderer), e.trusted))
        }
        .ok_or_else(|| {
            BrickError::NotFound(format!("brick '{brick_id}' is not mounted in {slot:?}"))
        })?;

        match (renderer)(slot) {
            Ok(Some(frag)) => {
                let clean = self.sanitize_if_needed(brick_id, slot, frag, trusted)?;
                Ok(Some(wrap_brick_fragment(brick_id, clean.html())))
            }
            Ok(None) => Ok(None),
            Err(err) => {
                self.emit_render_error(brick_id, slot, &err);
                Err(err)
            }
        }
    }

    /// Renders all mounted Bricks in `slot` inside `<div id="slot-<slot_name>">...</div>`.
    pub fn render_slot(&self, slot: UiSlot) -> Result<HtmlFragment, BrickError> {
        let entries: Vec<(String, SlotRenderer, bool)> = {
            let slots = self.slots.read().expect("slots lock poisoned");
            slots
                .get(&slot)
                .map(|s| {
                    s.entries
                        .iter()
                        .map(|e| (e.info.brick_id.clone(), Arc::clone(&e.renderer), e.trusted))
                        .collect()
                })
                .unwrap_or_default()
        };

        let mut body = String::new();
        for (brick_id, renderer, trusted) in entries {
            match (renderer)(slot) {
                Ok(Some(frag)) => {
                    if let Ok(clean) = self.sanitize_if_needed(&brick_id, slot, frag, trusted) {
                        body.push_str(wrap_brick_fragment(&brick_id, clean.html()).html());
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    self.emit_render_error(&brick_id, slot, &err);
                }
            }
        }

        Ok(HtmlFragment::new(format!(
            "<div id=\"slot-{}\">{body}</div>",
            slot.slot_name()
        )))
    }

    fn sanitize_if_needed(
        &self,
        brick_id: &str,
        slot: UiSlot,
        frag: HtmlFragment,
        trusted: bool,
    ) -> Result<HtmlFragment, BrickError> {
        if trusted {
            return Ok(frag);
        }
        match HtmlFragment::sanitize_with_report(frag) {
            Ok((clean, removed)) => {
                if !removed.is_empty() {
                    if let Some(bus) = &self.bus {
                        let _ = bus.publish(
                            "core",
                            "brick:sanitized",
                            json!({
                                "brick_id": brick_id,
                                "slot": format!("{slot:?}"),
                                "removed": removed,
                            }),
                        );
                    }
                }
                Ok(clean)
            }
            Err(err) => {
                if let Some(bus) = &self.bus {
                    let _ = bus.publish(
                        "core",
                        "brick:sanitized",
                        json!({
                            "brick_id": brick_id,
                            "slot": format!("{slot:?}"),
                            "error": err.to_string(),
                        }),
                    );
                }
                self.emit_render_error(brick_id, slot, &err);
                Err(err)
            }
        }
    }

    /// Emits `ui:slot_refresh` so the UI host re-renders the targeted slot or Brick.
    pub fn request_refresh(&self, slot: UiSlot, brick_id: Option<&str>) -> Result<(), BrickError> {
        if let Some(bus) = &self.bus {
            bus.publish(
                brick_id.unwrap_or("core"),
                "ui:slot_refresh",
                json!({
                    "slot": slot,
                    "brick_id": brick_id,
                }),
            )?;
        }
        Ok(())
    }

    /// Unmounts `brick_id` from all slots and updates `active_brick_id` if needed.
    pub fn unmount_brick(&self, brick_id: &str) {
        let mut slots = self.slots.write().expect("slots lock poisoned");
        for state in slots.values_mut() {
            state.entries.retain(|e| e.info.brick_id != brick_id);
            if state.active_brick_id.as_deref() == Some(brick_id) {
                state.active_brick_id = state.entries.first().map(|e| e.info.brick_id.clone());
            }
        }
    }

    fn emit_render_error(&self, brick_id: &str, slot: UiSlot, err: &BrickError) {
        if let Some(bus) = &self.bus {
            let _ = bus.publish(
                "core",
                "brick:error",
                json!({
                    "brick_id": brick_id,
                    "slot": slot,
                    "error": err.to_string(),
                }),
            );
        }
    }
}

/// Converts a Brick ID (e.g. `"@official/file-explorer"`) into a DOM-safe `id` suffix.
pub fn sanitize_brick_id(brick_id: &str) -> String {
    let mut out = String::with_capacity(brick_id.len());
    let mut prev_dash = false;
    for ch in brick_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

fn sort_slot_entries(entries: &mut [SlotEntry]) {
    entries.sort_by(|a, b| {
        a.info
            .priority
            .cmp(&b.info.priority)
            .then_with(|| a.info.brick_id.cmp(&b.info.brick_id))
    });
}

fn wrap_brick_fragment(brick_id: &str, html: &str) -> HtmlFragment {
    HtmlFragment::new(format!(
        "<div id=\"brick-{}\">{html}</div>",
        sanitize_brick_id(brick_id)
    ))
}
