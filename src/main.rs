//! Pebble graphical client: Bevy + `bevy_voxel_world`.
//!
//! Offline (`cargo run`) renders a deterministic approximation of a Pebble
//! world. Online (`cargo run -- --online`) connects to the official server,
//! builds the world from `welcome.home_seed`, applies the server's edit
//! overlay and uploads local edits; see `network/` and `PROTOCOL.md`.
//!
//! The code is split by responsibility:
//!
//! - [`app`] / [`cli`] — app assembly, startup setup and argument parsing.
//! - [`player`] / [`world`] — movement and voxel world/save state.
//! - [`blocks`] / [`terrain`] / [`world_save`] — palette, generator and saves.
//! - [`chat`] — chat log, composer, `;` commands and chat UI.
//! - [`network`] / [`session`] / [`live_test`] — protocol session, event sync
//!   and live protocol tests.
//! - [`ui`] — HUD, creative inventory and read-only profile overlay.

mod app;
mod blocks;
mod chat;
mod cli;
mod inventory;
#[cfg(test)]
mod live_test;
mod network;
mod player;
mod protocol;
mod session;
mod terrain;
mod ui;
mod world;
mod world_save;

fn main() {
    app::run();
}
