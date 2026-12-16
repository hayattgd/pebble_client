use bevy::prelude::*;
use bevy_voxel_world::prelude::*;

use crate::network::NetCommand;
use crate::player::Player;
use crate::session::Net;
use crate::ui::inventory::InventoryView;
use crate::world::MainWorld;
use crate::world_save::{self, WorldEdits};

use super::Chat;

/// What a chat submission means: handled locally or forwarded to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandAction {
    /// Blank input: close the composer without sending.
    Empty,
    Help,
    Pos,
    Seed,
    Fly,
    Spawn,
    Clear,
    Inventory,
    SaveWorld(Option<String>),
    LoadWorld(Option<String>),
    Quit,
    /// Unrecognised `;command`: report locally instead of sending.
    Unknown(String),
    /// Forward verbatim as a `channel_chat` message (plain text or a `/command`,
    /// which the server may handle itself).
    Send(String),
}

/// Classify one chat submission. Pure so it can be unit-tested.
///
/// Local commands use a `;` prefix so `/` stays free for server commands;
/// anything not starting with `;` is forwarded verbatim.
pub(crate) fn command_action(input: &str) -> CommandAction {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return CommandAction::Empty;
    }
    let Some(command) = trimmed.strip_prefix(';') else {
        return CommandAction::Send(trimmed.to_owned());
    };
    let head = command
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match head.as_str() {
        "" => CommandAction::Empty,
        "help" => CommandAction::Help,
        "pos" => CommandAction::Pos,
        "seed" => CommandAction::Seed,
        "fly" => CommandAction::Fly,
        "spawn" => CommandAction::Spawn,
        "clear" => CommandAction::Clear,
        "inv" | "inventory" => CommandAction::Inventory,
        "save" | "saveworld" => CommandAction::SaveWorld(command_name(trimmed)),
        "load" | "loadworld" => CommandAction::LoadWorld(command_name(trimmed)),
        "quit" | "exit" => CommandAction::Quit,
        _ => CommandAction::Unknown(trimmed.to_owned()),
    }
}

/// Optional single-word argument of a local command, e.g. `;save hall`.
pub(crate) fn command_name(trimmed: &str) -> Option<String> {
    trimmed
        .split_whitespace()
        .nth(1)
        .map(|value| value.to_owned())
}

pub(crate) const COMMAND_HELP: &str = ";help ;pos ;seed ;fly ;spawn ;inv ;clear ;save ;load ;quit — text and /commands go to the server";

/// Execute one chat submission (local command or forwarded message).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_command(
    input: &str,
    chat: &mut Chat,
    view: &mut InventoryView,
    player: &mut Player,
    seed: u32,
    net: &Net,
    exit: &mut MessageWriter<AppExit>,
    default_world: &str,
    world: &mut VoxelWorld<MainWorld>,
    edits: &mut WorldEdits,
) {
    match command_action(input) {
        CommandAction::Empty => {}
        CommandAction::Help => chat.push_system(COMMAND_HELP),
        CommandAction::Pos => chat.push_system(format!(
            "pos {:.1}, {:.1}, {:.1} (eye y {:.2})",
            player.position.x,
            player.position.y,
            player.position.z,
            player.eye().y
        )),
        CommandAction::Seed => chat.push_system(format!("seed {seed}")),
        CommandAction::Fly => {
            player.fly = !player.fly;
            player.velocity = Vec3::ZERO;
            chat.push_system(if player.fly { "fly on" } else { "fly off" });
        }
        CommandAction::Spawn => {
            player.position = player.spawn;
            player.velocity = Vec3::ZERO;
            player.on_ground = false;
            chat.push_system(format!(
                "spawn {:.1}, {:.1}, {:.1}",
                player.spawn.x, player.spawn.y, player.spawn.z
            ));
        }
        CommandAction::Clear => chat.clear(),
        CommandAction::Inventory => {
            view.open = !view.open;
            view.dirty = true;
            if view.open {
                match &net.0 {
                    Some(handle) => {
                        handle.send(NetCommand::RequestProgress);
                        chat.push_system("inventory: requesting profile (get_progress)");
                    }
                    None => chat.push_system("inventory: offline, no profile source"),
                }
            } else {
                view.hovered = None;
            }
        }
        CommandAction::SaveWorld(name) => {
            let name = name.unwrap_or_else(|| default_world.to_owned());
            match world_save::save_world(&name, edits) {
                Ok(path) => {
                    chat.push_system(format!("saved {} edits to {}", edits.len(), path.display()))
                }
                Err(err) => chat.push_system(format!("save failed: {err:#}")),
            }
        }
        CommandAction::LoadWorld(name) => {
            let name = name.unwrap_or_else(|| default_world.to_owned());
            match world_save::load_world(&name) {
                Ok((path, blocks)) => {
                    let count = blocks.len();
                    world_save::apply_world(world, edits, &blocks);
                    chat.push_system(format!("loaded {count} edits from {}", path.display()));
                }
                Err(err) => chat.push_system(format!("load failed: {err:#}")),
            }
        }
        CommandAction::Quit => {
            let _ = exit.write(AppExit::Success);
        }
        CommandAction::Unknown(command) => chat.push_system(format!(
            "unknown {command} — local commands start with ';', try ;help"
        )),
        CommandAction::Send(text) => match &net.0 {
            Some(handle) => handle.send(NetCommand::Chat { text }),
            None => chat.push_system("chat needs --online"),
        },
    }
}
