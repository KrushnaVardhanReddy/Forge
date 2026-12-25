//! Public traits, manifest schema, and context interfaces for BrickIDE.

pub mod error;
pub mod manifest;
mod sanitize;
pub mod traits;
pub mod types;
pub mod wasm;

pub use error::BrickError;
pub use manifest::{
    BrickManifest, BrickMetadata, BrickTier, Capability, PermissionsConfig, RestartPolicy,
    SidecarConfig, ThemeConfig, UiConfig, UiSlot, WasmConfig, BRICK_SDK_VERSION,
    DEFAULT_SIDECAR_STARTUP_TIMEOUT_MS, DEFAULT_UI_ENTRY, DEFAULT_WASM_ENTRY,
    DEFAULT_WASM_FUEL_LIMIT, DEFAULT_WASM_MEMORY_LIMIT_BYTES, WASM_ABI_VERSION,
};
pub use traits::{BrickContext, BrickExtension};
pub use types::{
    BrickEvent, BufferId, BufferSnapshot, FsEntry, HtmlFragment, Position, SubscriptionId,
    TextEdit,
};
