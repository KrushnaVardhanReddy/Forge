use brick_sdk::{BrickError, BrickEvent, SubscriptionId};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Default maximum synchronous re-entrant event dispatch depth.
pub const DEFAULT_MAX_EVENT_DEPTH: usize = 32;

/// Callback invoked when an event matches a subscription.
pub type EventCallback = Arc<dyn Fn(&BrickEvent) -> Result<(), BrickError> + Send + Sync>;

/// Callback invoked when a registered command is dispatched.
pub type CommandCallback =
    Arc<dyn Fn(&str, serde_json::Value) -> Result<serde_json::Value, BrickError> + Send + Sync>;

thread_local! {
    static EVENT_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct DepthGuard;

impl DepthGuard {
    fn enter(max_depth: usize) -> Result<Self, BrickError> {
        let current = EVENT_DEPTH.with(|d| d.get());
        if current >= max_depth {
            return Err(BrickError::EventLoopLimitExceeded { max_depth });
        }
        EVENT_DEPTH.with(|d| d.set(current + 1));
        Ok(Self)
    }
}

impl Drop for DepthGuard {
    fn drop(&mut self) {
        EVENT_DEPTH.with(|d| {
            let current = d.get();
            d.set(current.saturating_sub(1));
        });
    }
}

#[derive(Clone)]
struct SubscriptionEntry {
    id: SubscriptionId,
    subscriber_id: String,
    pattern: String,
    callback: EventCallback,
    internal: bool,
}

/// Metadata about a command registered on the [`EventCommandBus`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandInfo {
    /// Registered command name.
    pub command: String,
    /// Owning brick id, or `"core"` for core-owned commands.
    pub owner: String,
}

#[derive(Clone)]
struct CommandEntry {
    owner_id: String,
    callback: CommandCallback,
    internal: bool,
}

/// Default maximum number of pending async commands.
pub const MAX_PENDING_ASYNC: usize = 1024;
/// Default timeout for pending async commands (60 seconds).
pub const DEFAULT_ASYNC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Decoupled pub/sub Event and Command Bus shared between `brick-core` and Bricks.
pub struct EventCommandBus {
    max_depth: usize,
    next_sequence: AtomicU64,
    next_sub_id: AtomicU64,
    next_async_id: AtomicU64,
    subscriptions: RwLock<Vec<SubscriptionEntry>>,
    commands: RwLock<HashMap<String, CommandEntry>>,
    pending_async: std::sync::Mutex<HashMap<u64, std::time::Instant>>,
}

impl Default for EventCommandBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventCommandBus {
    /// Creates a new bus with [`DEFAULT_MAX_EVENT_DEPTH`].
    pub fn new() -> Self {
        Self::with_max_depth(DEFAULT_MAX_EVENT_DEPTH)
    }

    /// Creates a new bus with a custom maximum re-entrant event depth.
    pub fn with_max_depth(max_depth: usize) -> Self {
        Self {
            max_depth: max_depth.max(1),
            next_sequence: AtomicU64::new(1),
            next_sub_id: AtomicU64::new(1),
            next_async_id: AtomicU64::new(1),
            subscriptions: RwLock::new(Vec::new()),
            commands: RwLock::new(HashMap::new()),
            pending_async: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Subscribes `subscriber_id` to events matching `topic_pattern` (exact, `"prefix:*"`, or `"*"`).
    pub fn subscribe(
        &self,
        subscriber_id: &str,
        topic_pattern: &str,
        callback: EventCallback,
    ) -> Result<SubscriptionId, BrickError> {
        self.subscribe_with_kind(subscriber_id, topic_pattern, callback, false)
    }

    /// Registers an internal core subscription excluded from public `subscription_count()`.
    pub(crate) fn subscribe_internal(
        &self,
        subscriber_id: &str,
        topic_pattern: &str,
        callback: EventCallback,
    ) -> Result<SubscriptionId, BrickError> {
        self.subscribe_with_kind(subscriber_id, topic_pattern, callback, true)
    }

    fn subscribe_with_kind(
        &self,
        subscriber_id: &str,
        topic_pattern: &str,
        callback: EventCallback,
        internal: bool,
    ) -> Result<SubscriptionId, BrickError> {
        if topic_pattern.trim().is_empty() {
            return Err(BrickError::InvalidInput(
                "topic pattern must not be empty".to_string(),
            ));
        }

        let id = SubscriptionId::new(self.next_sub_id.fetch_add(1, Ordering::Relaxed));
        let entry = SubscriptionEntry {
            id,
            subscriber_id: subscriber_id.to_string(),
            pattern: topic_pattern.to_string(),
            callback,
            internal,
        };

        self.subscriptions
            .write()
            .expect("subscriptions lock poisoned")
            .push(entry);
        Ok(id)
    }

    /// Removes a subscription by ID, returning `true` if one was removed.
    pub fn unsubscribe(&self, sub_id: SubscriptionId) -> bool {
        let mut subs = self
            .subscriptions
            .write()
            .expect("subscriptions lock poisoned");
        let before = subs.len();
        subs.retain(|s| s.id != sub_id);
        subs.len() != before
    }

    /// Publishes an event onto the bus and invokes all matching subscribers.
    pub fn publish(
        &self,
        source: &str,
        topic: &str,
        payload: serde_json::Value,
    ) -> Result<u64, BrickError> {
        if topic.trim().is_empty() {
            return Err(BrickError::InvalidInput(
                "event topic must not be empty".to_string(),
            ));
        }

        if topic == "command:completed" {
            if let Some(req_id) = payload.get("request_id").and_then(|v| v.as_u64()) {
                let was_pending = self
                    .pending_async
                    .lock()
                    .expect("pending_async lock poisoned")
                    .remove(&req_id)
                    .is_some();
                if !was_pending {
                    return Ok(0);
                }
            }
        }

        let _guard = DepthGuard::enter(self.max_depth)?;
        let sequence = self.next_sequence.fetch_add(1, Ordering::Relaxed);
        let event = BrickEvent {
            topic: topic.to_string(),
            source: source.to_string(),
            payload,
            sequence,
        };

        // Snapshot matching callbacks before invoking them so callbacks can safely re-enter the bus.
        let matching: Vec<SubscriptionEntry> = {
            let subs = self
                .subscriptions
                .read()
                .expect("subscriptions lock poisoned");
            subs.iter()
                .filter(|s| topic_matches(&s.pattern, &event.topic))
                .cloned()
                .collect()
        };

        for sub in matching {
            if let Err(err) = (sub.callback)(&event) {
                if matches!(err, BrickError::EventLoopLimitExceeded { .. }) {
                    return Err(err);
                }
                if event.topic != "brick:error" {
                    let _ = self.publish(
                        "core",
                        "brick:error",
                        serde_json::json!({
                            "brick_id": sub.subscriber_id,
                            "topic": event.topic,
                            "error": err.to_string(),
                        }),
                    );
                }
            }
        }

        Ok(sequence)
    }

    /// Registers a named command owned by `owner_id`.
    pub fn register_command(
        &self,
        owner_id: &str,
        command: &str,
        callback: CommandCallback,
    ) -> Result<(), BrickError> {
        self.register_command_with_kind(owner_id, command, callback, false)
    }

    /// Registers an internal core command excluded from public `command_count()`.
    pub(crate) fn register_internal_command(
        &self,
        owner_id: &str,
        command: &str,
        callback: CommandCallback,
    ) -> Result<(), BrickError> {
        self.register_command_with_kind(owner_id, command, callback, true)
    }

    fn register_command_with_kind(
        &self,
        owner_id: &str,
        command: &str,
        callback: CommandCallback,
        internal: bool,
    ) -> Result<(), BrickError> {
        if command.trim().is_empty() {
            return Err(BrickError::InvalidInput(
                "command name must not be empty".to_string(),
            ));
        }

        let mut cmds = self.commands.write().expect("commands lock poisoned");
        if cmds.contains_key(command) {
            return Err(BrickError::AlreadyExists(format!(
                "command '{command}' is already registered"
            )));
        }

        cmds.insert(
            command.to_string(),
            CommandEntry {
                owner_id: owner_id.to_string(),
                callback,
                internal,
            },
        );
        Ok(())
    }

    /// Dispatches a registered command by name.
    pub fn dispatch_command(
        &self,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        let entry = {
            let cmds = self.commands.read().expect("commands lock poisoned");
            cmds.get(command).cloned()
        }
        .ok_or_else(|| BrickError::NotFound(format!("command '{command}' not registered")))?;

        (entry.callback)(command, payload)
    }

    /// Dispatches a registered command asynchronously, returning a `request_id` immediately
    /// and publishing `command:accepted { "request_id", "command" }`.
    pub fn dispatch_command_async(
        &self,
        command: &str,
        mut payload: serde_json::Value,
    ) -> Result<u64, BrickError> {
        let entry = {
            let cmds = self.commands.read().expect("commands lock poisoned");
            cmds.get(command).cloned()
        }
        .ok_or_else(|| BrickError::NotFound(format!("command '{command}' not registered")))?;

        self.expire_pending_async(DEFAULT_ASYNC_TIMEOUT);

        let req_id = self.next_async_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = self
                .pending_async
                .lock()
                .expect("pending_async lock poisoned");
            if pending.len() >= MAX_PENDING_ASYNC {
                return Err(BrickError::Internal(format!(
                    "pending async command limit ({MAX_PENDING_ASYNC}) reached"
                )));
            }
            pending.insert(req_id, std::time::Instant::now());
        }

        self.publish(
            "core",
            "command:accepted",
            serde_json::json!({
                "request_id": req_id,
                "command": command,
            }),
        )?;

        if let Some(obj) = payload.as_object_mut() {
            obj.entry("request_id")
                .or_insert_with(|| serde_json::json!(req_id));
        }
        let _ = (entry.callback)(command, payload)?;

        Ok(req_id)
    }

    /// Returns the number of currently pending async commands.
    pub fn pending_async_count(&self) -> usize {
        self.pending_async
            .lock()
            .expect("pending_async lock poisoned")
            .len()
    }

    /// Expires pending async commands older than `max_age`, publishing `command:completed`
    /// with `ok: false, error: "timeout"` for each.
    pub fn expire_pending_async(&self, max_age: std::time::Duration) -> usize {
        let now = std::time::Instant::now();
        let expired_ids: Vec<u64> = {
            let pending = self
                .pending_async
                .lock()
                .expect("pending_async lock poisoned");
            pending
                .iter()
                .filter(|(_, started)| now.duration_since(**started) >= max_age)
                .map(|(id, _)| *id)
                .collect()
        };

        let count = expired_ids.len();
        for req_id in expired_ids {
            let _ = self.publish(
                "core",
                "command:completed",
                serde_json::json!({
                    "request_id": req_id,
                    "ok": false,
                    "error": "timeout",
                }),
            );
        }
        count
    }

    /// Removes all subscriptions and registered commands owned by `brick_id`.
    pub fn remove_brick(&self, brick_id: &str) {
        self.subscriptions
            .write()
            .expect("subscriptions lock poisoned")
            .retain(|s| s.subscriber_id != brick_id);

        self.commands
            .write()
            .expect("commands lock poisoned")
            .retain(|_, entry| entry.owner_id != brick_id);
    }

    /// Returns the number of active non-internal event subscriptions.
    pub fn subscription_count(&self) -> usize {
        self.subscriptions
            .read()
            .expect("subscriptions lock poisoned")
            .iter()
            .filter(|s| !s.internal)
            .count()
    }

    /// Returns the number of registered non-internal commands.
    pub fn command_count(&self) -> usize {
        self.commands
            .read()
            .expect("commands lock poisoned")
            .values()
            .filter(|entry| !entry.internal)
            .count()
    }

    /// Returns all registered commands with their owners, sorted by command name.
    pub fn registered_commands(&self) -> Vec<CommandInfo> {
        let mut list: Vec<CommandInfo> = self
            .commands
            .read()
            .expect("commands lock poisoned")
            .iter()
            .map(|(command, entry)| CommandInfo {
                command: command.clone(),
                owner: entry.owner_id.clone(),
            })
            .collect();
        list.sort_by(|a, b| a.command.cmp(&b.command));
        list
    }
}

fn topic_matches(pattern: &str, topic: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return topic.starts_with(prefix);
    }
    pattern == topic
}
