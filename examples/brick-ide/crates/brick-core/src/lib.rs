//! Microkernel core for BrickIDE: Text Buffer Engine, UI Slot Manager, Event & Command Bus, and Brick Host.

pub mod buffer;
pub mod bus;
pub mod host;
pub mod loader;
pub mod sidecar;
pub mod slots;
pub mod wasm;

pub use buffer::{BufferManager, TextBuffer};
pub use bus::{CommandCallback, EventCallback, EventCommandBus, DEFAULT_MAX_EVENT_DEPTH};
pub use host::{BrickHost, MAX_FS_READ_BYTES};
pub use loader::{
    confine_package_path, default_user_plugins_dir, BrickInstaller, BrickLoader, BrickUserConfig,
    DiscoveredBrick, DiscoveryConfig, InstalledBrickInfo, LoadFailure, LoadReport,
    UiOnlyBrickAdapter,
};
pub use sidecar::SidecarBrickAdapter;
pub use slots::{sanitize_brick_id, SlotInfo, SlotManager, SlotRenderer};
pub use wasm::WasmBrickAdapter;
