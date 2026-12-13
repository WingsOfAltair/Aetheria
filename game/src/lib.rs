//! ============================================================================
//! LUMENFORGE ENGINE — lf-game (game/ crate)
//! Aetheria: authoritative world simulation + shared app (renderer, UI, VFX,
//! audio, scenes). The same WorldSim runs on the server (authority); clients
//! render state pushed over the wire (plus local VFX from events).
//! ============================================================================
pub mod sim;
pub mod sim_economy;
pub mod sim_quest;
pub mod sim_bot;
pub mod events;
pub mod save;
pub mod content_mgr;
pub mod level;
pub mod editor_ui;
pub mod client;
pub mod client_draw;

pub use sim::*;
pub use events::*;
pub use save::{CharSave, SaveSystem};
