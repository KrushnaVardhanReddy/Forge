//! Shared WASM linear-memory JSON C-ABI types and guest runtime helpers.

use crate::{
    BrickContext, BrickError, BrickEvent, BrickExtension, BufferId, BufferSnapshot, Capability,
    FsEntry, SubscriptionId, TextEdit, UiSlot,
};
use serde::de::{DeserializeOwned, Error as DeError};
use serde::{Deserialize, Deserializer, Serialize};
use std::alloc::{alloc, dealloc, Layout};
use std::path::PathBuf;

/// Packs a 32-bit guest pointer and length into a single 64-bit ABI return value.
pub fn pack_ptr_len(ptr: i32, len: i32) -> i64 {
    (((ptr as u32 as u64) << 32) | (len as u32 as u64)) as i64
}

/// Unpacks a 64-bit ABI value into `(ptr, len)` inside guest linear memory.
pub fn unpack_ptr_len(packed: i64) -> (i32, i32) {
    let bits = packed as u64;
    let ptr = (bits >> 32) as u32 as i32;
    let len = (bits & 0xFFFF_FFFF) as u32 as i32;
    (ptr, len)
}

/// Escapes untrusted text for safe inclusion in HTML fragments.
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Structured error returned inside `"brick"` host import JSON envelopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostErrorPayload {
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brick_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<Capability>,
}

impl HostErrorPayload {
    /// Converts a [`BrickError`] into a serializable [`HostErrorPayload`].
    pub fn from_brick_error(err: &BrickError) -> Self {
        match err {
            BrickError::PermissionDenied {
                brick_id,
                capability,
            } => Self {
                kind: "PermissionDenied".to_string(),
                message: err.to_string(),
                brick_id: Some(brick_id.clone()),
                capability: Some(*capability),
            },
            BrickError::NotFound(msg) => Self {
                kind: "NotFound".to_string(),
                message: msg.clone(),
                brick_id: None,
                capability: None,
            },
            BrickError::AlreadyExists(msg) => Self {
                kind: "AlreadyExists".to_string(),
                message: msg.clone(),
                brick_id: None,
                capability: None,
            },
            BrickError::InvalidInput(msg) => Self {
                kind: "InvalidInput".to_string(),
                message: msg.clone(),
                brick_id: None,
                capability: None,
            },
            BrickError::InvalidUtf8Boundary { .. } => Self {
                kind: "InvalidUtf8Boundary".to_string(),
                message: err.to_string(),
                brick_id: None,
                capability: None,
            },
            BrickError::EventLoopLimitExceeded { .. } => Self {
                kind: "EventLoopLimitExceeded".to_string(),
                message: err.to_string(),
                brick_id: None,
                capability: None,
            },
            BrickError::InvalidManifest(msg) => Self {
                kind: "InvalidManifest".to_string(),
                message: msg.clone(),
                brick_id: None,
                capability: None,
            },
            BrickError::Internal(msg) => Self {
                kind: "Internal".to_string(),
                message: msg.clone(),
                brick_id: None,
                capability: None,
            },
        }
    }

    /// Reconstructs a [`BrickError`] from a serialized host error payload.
    pub fn into_brick_error(self) -> BrickError {
        match self.kind.as_str() {
            "PermissionDenied" => {
                if let (Some(brick_id), Some(capability)) = (self.brick_id, self.capability) {
                    BrickError::PermissionDenied {
                        brick_id,
                        capability,
                    }
                } else {
                    BrickError::Internal(self.message)
                }
            }
            "NotFound" => BrickError::NotFound(self.message),
            "AlreadyExists" => BrickError::AlreadyExists(self.message),
            "InvalidInput" => BrickError::InvalidInput(self.message),
            "InvalidManifest" => BrickError::InvalidManifest(self.message),
            _ => BrickError::Internal(self.message),
        }
    }
}

/// JSON response envelope returned by `"brick"` host imports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum HostResponse<T> {
    Ok { ok: T },
    Err { error: HostErrorPayload },
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for HostResponse<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut obj = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
        if let Some(error_val) = obj.remove("error") {
            let error: HostErrorPayload =
                serde_json::from_value(error_val).map_err(D::Error::custom)?;
            return Ok(Self::Err { error });
        }
        if let Some(ok_val) = obj.remove("ok") {
            let ok: T = serde_json::from_value(ok_val).map_err(D::Error::custom)?;
            return Ok(Self::Ok { ok });
        }
        Err(D::Error::custom(
            "expected 'ok' or 'error' field in HostResponse",
        ))
    }
}

/// JSON response envelope returned by `brick_on_load`, `brick_on_unload`, and `brick_on_event`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GuestStatusResponse {
    Ok { ok: bool },
    Err { error: String },
}

/// JSON response envelope returned by `brick_render_slot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GuestRenderResponse {
    Html { html: Option<String> },
    Err { error: String },
}

/// JSON response envelope returned by `brick_on_command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GuestCommandResponse {
    Value { value: serde_json::Value },
    Err { error: String },
}

/// Allocates `len` bytes inside guest linear memory, returning `0` on invalid or failed allocation.
pub fn alloc_raw(len: i32) -> i32 {
    if len <= 0 {
        return 0;
    }
    let Ok(layout) = Layout::from_size_align(len as usize, 1) else {
        return 0;
    };
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        0
    } else {
        ptr as usize as i32
    }
}

/// Frees a byte buffer previously allocated with [`alloc_raw`].
///
/// # Safety
/// `ptr` must have been returned by [`alloc_raw`] with the exact same `len`.
pub unsafe fn dealloc_raw(ptr: i32, len: i32) {
    if ptr == 0 || len <= 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len as usize, 1) {
        unsafe { dealloc(ptr as u32 as usize as *mut u8, layout) };
    }
}

/// Copies `bytes` into a freshly allocated guest buffer and returns packed `(ptr, len)`.
pub fn alloc_bytes(bytes: &[u8]) -> i64 {
    let Ok(len) = i32::try_from(bytes.len()) else {
        return 0;
    };
    if len == 0 {
        return 0;
    }
    let ptr = alloc_raw(len);
    if ptr == 0 {
        return 0;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as u32 as usize as *mut u8, bytes.len());
    }
    pack_ptr_len(ptr, len)
}

/// Serializes `value` as JSON into guest linear memory and returns packed `(ptr, len)`.
pub fn pack_json<T: Serialize>(value: &T) -> i64 {
    match serde_json::to_vec(value) {
        Ok(bytes) => alloc_bytes(&bytes),
        Err(_) => 0,
    }
}

/// Borrows a UTF-8 string slice from `(ptr, len)` passed by the host.
///
/// # Safety
/// `(ptr, len)` must point to valid UTF-8 bytes in linear memory for the duration of the call.
pub unsafe fn read_str_arg<'a>(ptr: i32, len: i32) -> Result<&'a str, BrickError> {
    if len < 0 || (len > 0 && ptr == 0) {
        return Err(BrickError::InvalidInput(
            "invalid guest pointer/length argument".into(),
        ));
    }
    if len == 0 {
        return Ok("");
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as u32 as usize as *const u8, len as usize) };
    std::str::from_utf8(slice)
        .map_err(|err| BrickError::InvalidInput(format!("invalid UTF-8 argument: {err}")))
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "brick")]
extern "C" {
    fn host_subscribe(pat_ptr: i32, pat_len: i32) -> i64;
    fn host_emit_event(topic_ptr: i32, topic_len: i32, payload_ptr: i32, payload_len: i32) -> i64;
    fn host_register_command(cmd_ptr: i32, cmd_len: i32) -> i64;
    fn host_dispatch_command(
        cmd_ptr: i32,
        cmd_len: i32,
        payload_ptr: i32,
        payload_len: i32,
    ) -> i64;
    fn host_read_active_buffer() -> i64;
    fn host_read_buffer(buffer_id: u64) -> i64;
    fn host_apply_buffer_edit(buffer_id: u64, edit_ptr: i32, edit_len: i32) -> i64;
    fn host_fs_list_dir(path_ptr: i32, path_len: i32) -> i64;
    fn host_fs_read_file(path_ptr: i32, path_len: i32) -> i64;
    fn host_request_slot_refresh(slot_ptr: i32, slot_len: i32) -> i64;
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(unused_variables)]
mod host_stubs {
    pub(super) unsafe fn host_subscribe(_pat_ptr: i32, _pat_len: i32) -> i64 {
        0
    }
    pub(super) unsafe fn host_emit_event(
        _topic_ptr: i32,
        _topic_len: i32,
        _payload_ptr: i32,
        _payload_len: i32,
    ) -> i64 {
        0
    }
    pub(super) unsafe fn host_register_command(_cmd_ptr: i32, _cmd_len: i32) -> i64 {
        0
    }
    pub(super) unsafe fn host_dispatch_command(
        _cmd_ptr: i32,
        _cmd_len: i32,
        _payload_ptr: i32,
        _payload_len: i32,
    ) -> i64 {
        0
    }
    pub(super) unsafe fn host_read_active_buffer() -> i64 {
        0
    }
    pub(super) unsafe fn host_read_buffer(_buffer_id: u64) -> i64 {
        0
    }
    pub(super) unsafe fn host_apply_buffer_edit(
        _buffer_id: u64,
        _edit_ptr: i32,
        _edit_len: i32,
    ) -> i64 {
        0
    }
    pub(super) unsafe fn host_fs_list_dir(_path_ptr: i32, _path_len: i32) -> i64 {
        0
    }
    pub(super) unsafe fn host_fs_read_file(_path_ptr: i32, _path_len: i32) -> i64 {
        0
    }
    pub(super) unsafe fn host_request_slot_refresh(_slot_ptr: i32, _slot_len: i32) -> i64 {
        0
    }
}

#[cfg(not(target_arch = "wasm32"))]
use host_stubs::*;

fn decode_host_response<T: DeserializeOwned>(packed: i64) -> Result<T, BrickError> {
    if packed == 0 {
        return Err(BrickError::Internal(
            "host import returned empty response".into(),
        ));
    }
    let (ptr, len) = unpack_ptr_len(packed);
    if ptr == 0 || len <= 0 {
        return Err(BrickError::Internal(
            "host import returned invalid response pointer".into(),
        ));
    }
    let parsed: Result<HostResponse<T>, _> = unsafe {
        let slice = std::slice::from_raw_parts(ptr as u32 as usize as *const u8, len as usize);
        let res = serde_json::from_slice(slice);
        dealloc_raw(ptr, len);
        res
    };
    match parsed {
        Ok(HostResponse::Ok { ok }) => Ok(ok),
        Ok(HostResponse::Err { error }) => Err(error.into_brick_error()),
        Err(err) => Err(BrickError::Internal(format!(
            "failed to decode host response: {err}"
        ))),
    }
}

/// [`BrickContext`] implementation for `wasm32` guest Bricks backed by `"brick"` host imports.
#[derive(Debug, Default, Clone, Copy)]
pub struct WasmGuestContext {
    brick_id: &'static str,
}

impl WasmGuestContext {
    /// Creates a guest context associated with `brick_id`.
    pub const fn new(brick_id: &'static str) -> Self {
        Self { brick_id }
    }
}

impl BrickContext for WasmGuestContext {
    fn brick_id(&self) -> &str {
        self.brick_id
    }

    fn has_capability(&self, _cap: Capability) -> bool {
        false
    }

    fn subscribe(&self, topic_pattern: &str) -> Result<SubscriptionId, BrickError> {
        let pat = topic_pattern.as_bytes();
        let packed = unsafe { host_subscribe(pat.as_ptr() as usize as i32, pat.len() as i32) };
        decode_host_response(packed)
    }

    fn emit_event(&self, topic: &str, payload: serde_json::Value) -> Result<(), BrickError> {
        let topic_bytes = topic.as_bytes();
        let payload_bytes = serde_json::to_vec(&payload)
            .map_err(|err| BrickError::InvalidInput(err.to_string()))?;
        let packed = unsafe {
            host_emit_event(
                topic_bytes.as_ptr() as usize as i32,
                topic_bytes.len() as i32,
                payload_bytes.as_ptr() as usize as i32,
                payload_bytes.len() as i32,
            )
        };
        decode_host_response(packed)
    }

    fn register_command(&self, command: &str) -> Result<(), BrickError> {
        let cmd = command.as_bytes();
        let packed =
            unsafe { host_register_command(cmd.as_ptr() as usize as i32, cmd.len() as i32) };
        decode_host_response(packed)
    }

    fn dispatch_command(
        &self,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        let cmd = command.as_bytes();
        let payload_bytes = serde_json::to_vec(&payload)
            .map_err(|err| BrickError::InvalidInput(err.to_string()))?;
        let packed = unsafe {
            host_dispatch_command(
                cmd.as_ptr() as usize as i32,
                cmd.len() as i32,
                payload_bytes.as_ptr() as usize as i32,
                payload_bytes.len() as i32,
            )
        };
        decode_host_response(packed)
    }

    fn read_active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError> {
        let packed = unsafe { host_read_active_buffer() };
        decode_host_response(packed)
    }

    fn read_buffer(&self, id: BufferId) -> Result<BufferSnapshot, BrickError> {
        let packed = unsafe { host_read_buffer(id.as_u64()) };
        decode_host_response(packed)
    }

    fn apply_buffer_edit(&self, id: BufferId, edit: TextEdit) -> Result<u64, BrickError> {
        let edit_bytes =
            serde_json::to_vec(&edit).map_err(|err| BrickError::InvalidInput(err.to_string()))?;
        let packed = unsafe {
            host_apply_buffer_edit(
                id.as_u64(),
                edit_bytes.as_ptr() as usize as i32,
                edit_bytes.len() as i32,
            )
        };
        decode_host_response(packed)
    }

    fn request_slot_refresh(&self, slot: UiSlot) -> Result<(), BrickError> {
        let slot_bytes =
            serde_json::to_vec(&slot).map_err(|err| BrickError::InvalidInput(err.to_string()))?;
        let packed = unsafe {
            host_request_slot_refresh(
                slot_bytes.as_ptr() as usize as i32,
                slot_bytes.len() as i32,
            )
        };
        decode_host_response(packed)
    }

    fn workspace_root(&self) -> Option<PathBuf> {
        None
    }

    fn fs_list_dir(&self, rel_path: &str) -> Result<Vec<FsEntry>, BrickError> {
        let path = rel_path.as_bytes();
        let packed = unsafe { host_fs_list_dir(path.as_ptr() as usize as i32, path.len() as i32) };
        decode_host_response(packed)
    }

    fn fs_read_file(&self, rel_path: &str) -> Result<String, BrickError> {
        let path = rel_path.as_bytes();
        let packed = unsafe { host_fs_read_file(path.as_ptr() as usize as i32, path.len() as i32) };
        decode_host_response(packed)
    }
}

/// Dispatches `brick_on_load` for a guest [`BrickExtension`].
pub fn dispatch_on_load<T: BrickExtension>(ext: &T, ctx: &WasmGuestContext) -> i64 {
    let resp = match ext.on_load(ctx) {
        Ok(()) => GuestStatusResponse::Ok { ok: true },
        Err(err) => GuestStatusResponse::Err {
            error: err.to_string(),
        },
    };
    pack_json(&resp)
}

/// Dispatches `brick_on_unload` for a guest [`BrickExtension`].
pub fn dispatch_on_unload<T: BrickExtension>(ext: &T, ctx: &WasmGuestContext) -> i64 {
    let resp = match ext.on_unload(ctx) {
        Ok(()) => GuestStatusResponse::Ok { ok: true },
        Err(err) => GuestStatusResponse::Err {
            error: err.to_string(),
        },
    };
    pack_json(&resp)
}

/// Dispatches `brick_on_event` for a guest [`BrickExtension`].
///
/// # Safety
/// `(event_ptr, event_len)` must reference valid UTF-8 JSON bytes in guest linear memory.
pub unsafe fn dispatch_on_event<T: BrickExtension>(
    ext: &T,
    ctx: &WasmGuestContext,
    event_ptr: i32,
    event_len: i32,
) -> i64 {
    let result = (|| -> Result<(), BrickError> {
        let raw = unsafe { read_str_arg(event_ptr, event_len)? };
        let event: BrickEvent = serde_json::from_str(raw)
            .map_err(|err| BrickError::InvalidInput(format!("invalid event JSON: {err}")))?;
        ext.on_event(ctx, &event)
    })();
    let resp = match result {
        Ok(()) => GuestStatusResponse::Ok { ok: true },
        Err(err) => GuestStatusResponse::Err {
            error: err.to_string(),
        },
    };
    pack_json(&resp)
}

/// Dispatches `brick_on_command` for a guest [`BrickExtension`].
///
/// # Safety
/// `(cmd_ptr, cmd_len)` and `(payload_ptr, payload_len)` must reference valid UTF-8 bytes.
pub unsafe fn dispatch_on_command<T: BrickExtension>(
    ext: &T,
    ctx: &WasmGuestContext,
    cmd_ptr: i32,
    cmd_len: i32,
    payload_ptr: i32,
    payload_len: i32,
) -> i64 {
    let result = (|| -> Result<serde_json::Value, BrickError> {
        let command = unsafe { read_str_arg(cmd_ptr, cmd_len)? };
        let payload_raw = unsafe { read_str_arg(payload_ptr, payload_len)? };
        let payload: serde_json::Value = if payload_raw.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(payload_raw)
                .map_err(|err| BrickError::InvalidInput(format!("invalid payload JSON: {err}")))?
        };
        ext.on_command(ctx, command, payload)
    })();
    let resp = match result {
        Ok(value) => GuestCommandResponse::Value { value },
        Err(err) => GuestCommandResponse::Err {
            error: err.to_string(),
        },
    };
    pack_json(&resp)
}

/// Dispatches `brick_render_slot` for a guest [`BrickExtension`].
///
/// # Safety
/// `(slot_ptr, slot_len)` must reference valid UTF-8 JSON bytes for [`UiSlot`].
pub unsafe fn dispatch_render_slot<T: BrickExtension>(
    ext: &T,
    ctx: &WasmGuestContext,
    slot_ptr: i32,
    slot_len: i32,
) -> i64 {
    let result = (|| -> Result<Option<String>, BrickError> {
        let slot_raw = unsafe { read_str_arg(slot_ptr, slot_len)? };
        let slot: UiSlot = serde_json::from_str(slot_raw)
            .map_err(|err| BrickError::InvalidInput(format!("invalid slot JSON: {err}")))?;
        Ok(ext.render_slot(slot, ctx)?.map(|frag| frag.into_inner()))
    })();
    let resp = match result {
        Ok(html) => GuestRenderResponse::Html { html },
        Err(err) => GuestRenderResponse::Err {
            error: err.to_string(),
        },
    };
    pack_json(&resp)
}

/// Exports the BrickIDE Tier 2 WASM C-ABI symbols for a type implementing [`BrickExtension`] + [`Default`].
#[macro_export]
macro_rules! export_wasm_brick {
    ($brick_ty:ty) => {
        static __BRICK_INSTANCE: std::sync::OnceLock<$brick_ty> = std::sync::OnceLock::new();

        fn __brick() -> &'static $brick_ty {
            __BRICK_INSTANCE.get_or_init(<$brick_ty as Default>::default)
        }

        fn __brick_ctx() -> $crate::wasm::WasmGuestContext {
            $crate::wasm::WasmGuestContext::new(__brick().id())
        }

        #[no_mangle]
        pub extern "C" fn brick_alloc(len: i32) -> i32 {
            $crate::wasm::alloc_raw(len)
        }

        #[no_mangle]
        pub extern "C" fn brick_dealloc(ptr: i32, len: i32) {
            unsafe { $crate::wasm::dealloc_raw(ptr, len) }
        }

        #[no_mangle]
        pub extern "C" fn brick_on_load() -> i64 {
            let ctx = __brick_ctx();
            $crate::wasm::dispatch_on_load(__brick(), &ctx)
        }

        #[no_mangle]
        pub extern "C" fn brick_on_unload() -> i64 {
            let ctx = __brick_ctx();
            $crate::wasm::dispatch_on_unload(__brick(), &ctx)
        }

        #[no_mangle]
        pub extern "C" fn brick_on_event(event_ptr: i32, event_len: i32) -> i64 {
            let ctx = __brick_ctx();
            unsafe { $crate::wasm::dispatch_on_event(__brick(), &ctx, event_ptr, event_len) }
        }

        #[no_mangle]
        pub extern "C" fn brick_on_command(
            cmd_ptr: i32,
            cmd_len: i32,
            payload_ptr: i32,
            payload_len: i32,
        ) -> i64 {
            let ctx = __brick_ctx();
            unsafe {
                $crate::wasm::dispatch_on_command(
                    __brick(),
                    &ctx,
                    cmd_ptr,
                    cmd_len,
                    payload_ptr,
                    payload_len,
                )
            }
        }

        #[no_mangle]
        pub extern "C" fn brick_render_slot(slot_ptr: i32, slot_len: i32) -> i64 {
            let ctx = __brick_ctx();
            unsafe { $crate::wasm::dispatch_render_slot(__brick(), &ctx, slot_ptr, slot_len) }
        }
    };
}
