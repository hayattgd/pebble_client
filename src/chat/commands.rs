use bevy::prelude::*;
use bevy_voxel_world::prelude::*;

use crate::lua::LuaMods;
use crate::network::{JoinRealm, NetCommand};
use crate::player::Player;
use crate::pose::Pose;
use crate::session::{Net, RealmDirectory, ServerRoster};
use crate::survival::{GameMode, Survival};
use crate::terrain::MAX_HEIGHT;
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
    /// Return to the spawn point (`;spawn`, `;kill`).
    Spawn,
    /// Set the spawn point here (`;spawnpoint`).
    SpawnPoint,
    /// Respawn at the spawn point (`;kill`).
    Kill,
    /// Teleport args: `<x> <y> <z> [yaw pitch]` (`;tp`).
    Teleport(String),
    /// Switch realm (`/dim home`, `/dim hall`, `/home`).
    JoinRealm(JoinRealm),
    /// `/realm [name]`: list realms or join a dimension by title/key.
    Realm(Option<String>),
    /// `;list`: every player connected to the server (from `roster`).
    List,
    /// Clear this client's chat log (`;clear`, `;clearchat`).
    ClearChat,
    Inventory,
    SaveWorld(Option<String>),
    LoadWorld(Option<String>),
    Quit,
    /// `;pose` (no argument lists the choices).
    Pose(Option<Pose>),
    /// `;pose <name>` with an unrecognised name.
    BadPose(String),
    /// `;say`: show a line locally without sending it.
    Say(String),
    /// `;survival` / `;creative`: switch the client-local game mode.
    GameMode(GameMode),
    /// A known official command this client cannot perform.
    Unsupported(String),
    /// An unrecognised local command: report locally instead of sending.
    Unknown(String),
    /// Forward verbatim as a `channel_chat` message — plain text and `/commands`.
    Send(String),
}

/// Official client commands that exist in build 1207 but have no local
/// implementation here. They are reported locally and never broadcast as
/// public chat (important for `/msg`, `/r`, `/friend`, …).
const UNSUPPORTED_COMMANDS: &[&str] = &[
    "new",
    "newdungeon",
    "newworld",
    "regen",
    "reload",
    "loot",
    "create",
    "worldrules",
    "mats",
    "gamemode",
    "time",
    "give",
    "wear",
    "trim",
    "back",
    "summon",
    "pig",
    "goto",
    "heal",
    "crystal",
    "bonus",
    "mana",
    "pickup",
    "damage",
    "effect",
    "particle",
    "anims",
    "setblock",
    "fill",
    "structure",
    "dungeon",
    "fossil",
    "sea",
    "grow",
    "chests",
    "frog",
    "snowman",
    "trader",
    "fireflies",
    "bugs",
    "glassfx",
    "chime",
    "music",
    "birds",
    "weather",
    "book",
    "tossbook",
    "portals",
    "lostbooks",
    "locate",
    "findblock",
    "leaderboard",
    "auction",
    "shop",
    "friend",
    "friends",
    "visit",
    "list",
    "msg",
    "message",
    "w",
    "whisper",
    "r",
    "reply",
    "tpa",
    "tpaccept",
    "mute",
    "unmute",
    "op",
    "deop",
    "kick",
    "ban",
    "unban",
    "test",
    "testsave",
    "mirror",
    "painting",
    "fire",
    "waterfx",
    "props",
    "rareloot",
    "skel",
    "sneak",
    "worldkind",
    "echo",
    "spectator",
];

/// Classify one chat submission. Pure so it can be unit-tested.
///
/// Only a `;` prefix selects the local dispatcher (this client's command/hack
/// extension). Plain text **and every `/command`** are forwarded verbatim as
/// `channel_chat`; slash commands are not intercepted.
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
        "help" | "commands" | "?" => CommandAction::Help,
        "realm" => {
            let name = command_rest(trimmed);
            CommandAction::Realm((!name.is_empty()).then_some(name))
        }
        "list" => CommandAction::List,
        "pos" | "where" => CommandAction::Pos,
        "seed" => CommandAction::Seed,
        "fly" => CommandAction::Fly,
        "spawn" => CommandAction::Spawn,
        "spawnpoint" => CommandAction::SpawnPoint,
        "kill" => CommandAction::Kill,
        "tp" | "teleport" => CommandAction::Teleport(command_rest(trimmed)),
        "dim" => match command_name(trimmed)
            .map(|word| word.to_ascii_lowercase())
            .as_deref()
        {
            Some("home") => CommandAction::JoinRealm(JoinRealm::Home),
            Some("hall") | Some("hub") => CommandAction::JoinRealm(JoinRealm::Hall),
            _ => CommandAction::Unsupported(trimmed.to_owned()),
        },
        "home" => CommandAction::JoinRealm(JoinRealm::Home),
        "hub" => CommandAction::JoinRealm(JoinRealm::Hall),
        "clearchat" | "clear" => CommandAction::ClearChat,
        "inv" | "inventory" => CommandAction::Inventory,
        "save" | "saveworld" => CommandAction::SaveWorld(command_name(trimmed)),
        "load" | "loadworld" => CommandAction::LoadWorld(command_name(trimmed)),
        "survival" => CommandAction::GameMode(GameMode::Survival),
        "creative" => CommandAction::GameMode(GameMode::Creative),
        "quit" | "exit" => CommandAction::Quit,
        "say" => CommandAction::Say(command_rest(trimmed)),
        "pose" => match command_name(trimmed) {
            None => CommandAction::Pose(None),
            Some(word) => match Pose::parse(&word) {
                Some(pose) => CommandAction::Pose(Some(pose)),
                None => CommandAction::BadPose(word),
            },
        },
        // Convenience shortcuts for `pose <name>`.
        "sit" | "swim" | "crawl" | "ride" | "stand" => {
            CommandAction::Pose(Pose::parse(head.as_str()))
        }
        other if UNSUPPORTED_COMMANDS.contains(&other) => {
            CommandAction::Unsupported(trimmed.to_owned())
        }
        _ => CommandAction::Unknown(trimmed.to_owned()),
    }
}

/// Optional single-word argument of a local command, e.g. `/save hall`.
pub(crate) fn command_name(trimmed: &str) -> Option<String> {
    trimmed
        .split_whitespace()
        .nth(1)
        .map(|value| value.to_owned())
}

/// Everything after the command word, e.g. `/say hello there`.
fn command_rest(trimmed: &str) -> String {
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    parts.next();
    parts.next().unwrap_or_default().trim().to_owned()
}

pub(crate) const COMMAND_HELP: &[&str] = &[
    "local commands (prefix ;):",
    ";help ;commands ;list ;realm [name] ;seed ;pos ;fly ;kill ;spawnpoint",
    ";tp <x> <y> <z> [yaw pitch] ;dim home|hall ;home ;clearchat ;say <text>",
    ";pose [stand|sit|swim|crawl|ride] ;sit ;swim ;crawl ;ride ;stand",
    ";inv ;save [name] ;load [name] ;quit ;clear ;survival ;creative",
    "plain text and /commands are sent to the server as channel_chat",
];

/// Parse one `/tp` coordinate (``~` means here, optional `~offset`).
fn tp_coord(token: &str, base: f32) -> Result<f32, String> {
    let value = if let Some(rest) = token.strip_prefix('~') {
        let offset = if rest.is_empty() {
            0.0
        } else {
            rest.parse::<f32>()
                .map_err(|_| format!("bad coordinate {token:?}"))?
        };
        base + offset
    } else {
        token
            .parse::<f32>()
            .map_err(|_| format!("bad coordinate {token:?}"))?
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("bad coordinate {token:?}"))
    }
}

/// Resolve `/tp <x> <y> <z> [yaw pitch]` against the current position.
fn parse_teleport(args: &str, current: Vec3) -> Result<(Vec3, Option<f32>, Option<f32>), String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    if words.len() < 3 || words.len() > 5 {
        return Err("usage: /tp <x> <y> <z> [yaw pitch]".to_owned());
    }
    let x = tp_coord(words[0], current.x)?;
    let y = tp_coord(words[1], current.y)?.clamp(0.0, (MAX_HEIGHT + 8) as f32);
    let z = tp_coord(words[2], current.z)?;
    let parse_angle = |word: &str| -> Result<f32, String> {
        word.parse::<f32>()
            .map_err(|_| format!("bad angle {word:?}"))
            .and_then(|value| {
                if value.is_finite() {
                    Ok(value.to_radians())
                } else {
                    Err(format!("bad angle {word:?}"))
                }
            })
    };
    let yaw = words.get(3).map(|word| parse_angle(word)).transpose()?;
    let pitch = words.get(4).map(|word| parse_angle(word)).transpose()?;
    Ok((Vec3::new(x, y, z), yaw, pitch))
}

/// Execute one chat submission (local command or forwarded plain text).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_command(
    input: &str,
    chat: &mut Chat,
    view: &mut InventoryView,
    player: &mut Player,
    survival: &mut Survival,
    seed: u32,
    net: &Net,
    directory: &RealmDirectory,
    roster: &ServerRoster,
    mods: &mut LuaMods,
    exit: &mut MessageWriter<AppExit>,
    default_world: &str,
    world: &mut VoxelWorld<MainWorld>,
    edits: &mut WorldEdits,
) {
    let action = command_action(input);
    if matches!(
        &action,
        CommandAction::Unknown(_) | CommandAction::Unsupported(_)
    ) {
        if let Some(lines) = mods.run_command(input) {
            for line in lines {
                chat.push_system(line);
            }
            return;
        }
    }
    match action {
        CommandAction::Empty => {}
        CommandAction::Help => {
            for line in COMMAND_HELP {
                chat.push_system(*line);
            }
            let mod_commands = mods.command_names();
            if !mod_commands.is_empty() {
                let names: Vec<String> =
                    mod_commands.iter().map(|name| format!(";{name}")).collect();
                chat.push_system(format!("lua mod commands: {}", names.join(" ")));
            }
        }
        CommandAction::Pos => chat.push_system(format!(
            "pos {:.1}, {:.1}, {:.1} (eye y {:.2}, pose {})",
            player.position.x,
            player.position.y,
            player.position.z,
            player.eye().y,
            player.pose.label()
        )),
        CommandAction::Seed => chat.push_system(format!("seed {seed}")),
        CommandAction::Fly => {
            player.fly = !player.fly;
            player.velocity = Vec3::ZERO;
            chat.push_system(if player.fly { "fly on" } else { "fly off" });
        }
        CommandAction::Spawn | CommandAction::Kill => {
            survival.respawn();
            player.position = player.spawn;
            player.velocity = Vec3::ZERO;
            player.on_ground = false;
            player.pose = Pose::Stand;
            chat.push_system(format!(
                "spawn {:.1}, {:.1}, {:.1}",
                player.spawn.x, player.spawn.y, player.spawn.z
            ));
        }
        CommandAction::SpawnPoint => {
            player.spawn = player.position;
            chat.push_system(format!(
                "spawnpoint set to {:.1}, {:.1}, {:.1}",
                player.position.x, player.position.y, player.position.z
            ));
        }
        CommandAction::Teleport(args) => match parse_teleport(&args, player.position) {
            Ok((position, yaw, pitch)) => {
                player.position = position;
                player.velocity = Vec3::ZERO;
                if let Some(yaw) = yaw {
                    player.yaw = yaw;
                }
                if let Some(pitch) = pitch {
                    player.pitch = pitch.clamp(-1.53, 1.53);
                }
                chat.push_system(format!(
                    "teleported to {:.1}, {:.1}, {:.1}",
                    position.x, position.y, position.z
                ));
            }
            Err(err) => chat.push_system(err),
        },
        CommandAction::JoinRealm(realm) => match &net.0 {
            Some(handle) => {
                let label = match realm {
                    JoinRealm::Home => "home",
                    JoinRealm::Hall => "hall",
                };
                handle.send(NetCommand::JoinRealm(realm));
                chat.push_system(format!("joining {label}…"));
            }
            None => chat.push_system("realm switching needs --online"),
        },
        CommandAction::Realm(name) => match name {
            None => {
                let current = directory.current_label();
                let names: Vec<&str> = directory
                    .entries
                    .iter()
                    .map(|entry| entry.title.as_str())
                    .filter(|title| !title.is_empty())
                    .collect();
                if names.is_empty() {
                    chat.push_system(format!(
                        "Current realm | {current} · Public dimensions | (none loaded)"
                    ));
                } else {
                    chat.push_system(format!(
                        "Current realm | {current} · Public dimensions | {}",
                        names.join(", ")
                    ));
                }
            }
            Some(name) => match directory.resolve(&name) {
                Some(entry) => match &net.0 {
                    Some(handle) => {
                        handle.send(NetCommand::JoinRealmKey(entry.key.clone()));
                        chat.push_system(format!("joining realm {} ({})…", entry.title, entry.key));
                    }
                    None => chat.push_system("realm switching needs --online"),
                },
                // A direct dimension key works even before the directory loads.
                None if name.starts_with("book-") || name.starts_with('.') => match &net.0 {
                    Some(handle) => {
                        handle.send(NetCommand::JoinRealmKey(name.clone()));
                        chat.push_system(format!("joining realm {name}…"));
                    }
                    None => chat.push_system("realm switching needs --online"),
                },
                None => chat.push_system(format!(
                    "realm {name:?} not found; use /realm to list public dimensions"
                )),
            },
        },
        CommandAction::List => {
            if net.0.is_none() {
                chat.push_system("list needs --online");
            } else {
                let names: Vec<&str> = roster
                    .players
                    .iter()
                    .map(|player| player.name.as_str())
                    .collect();
                chat.push_system(format!("Online ({}): {}", names.len(), names.join(", ")));
            }
        }
        CommandAction::ClearChat => chat.clear(),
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
        CommandAction::Pose(pose) => match pose {
            None => chat.push_system(format!(
                "pose {} (current {}); also Z sit, X swim, G crawl, K ride",
                Pose::names(),
                player.pose.label()
            )),
            Some(pose) => {
                player.pose = pose;
                if pose.is_seated() {
                    player.velocity = Vec3::ZERO;
                }
                chat.push_system(pose_note(pose));
            }
        },
        CommandAction::BadPose(word) => {
            chat.push_system(format!("unknown pose {word} — poses: {}", Pose::names()))
        }
        CommandAction::Say(text) => {
            if text.is_empty() {
                chat.push_system("usage: ;say <message>");
            } else {
                chat.push_system(text);
            }
        }
        CommandAction::GameMode(mode) => {
            survival.set_mode(mode);
            player.velocity = Vec3::ZERO;
            chat.push_system(format!(
                "game mode: {} (client-local; not synced to the server)",
                mode.label()
            ));
        }
        CommandAction::Unsupported(command) => chat.push_system(format!(
            "{command}: not available in this client (see ;help)"
        )),
        CommandAction::Unknown(command) => chat.push_system(format!(
            "{command}: unknown local command (use ;help, or type without ; to chat)"
        )),
        CommandAction::Send(text) => match &net.0 {
            Some(handle) => handle.send(NetCommand::Chat { text }),
            None => chat.push_system("chat needs --online"),
        },
    }
}

/// Feedback for a pose change; every pose changes the outgoing `pose_motion`.
fn pose_note(pose: Pose) -> String {
    match pose {
        Pose::Stand => "pose stand (motion stage 0)".to_owned(),
        Pose::Swim => "pose swim (motion swimming bit)".to_owned(),
        Pose::Sit => "pose sit (motion stage 1)".to_owned(),
        Pose::Crawl => "pose crawl (motion sneak flag + stage 2)".to_owned(),
        Pose::Ride => "pose ride (motion stage 3)".to_owned(),
    }
}
