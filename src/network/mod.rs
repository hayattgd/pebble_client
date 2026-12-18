//! Background network session for online play.
//!
//! [`connect`] performs the TCP + TLS handshake and the `hello` → `welcome`
//! exchange synchronously, so the caller knows `home_seed` before the voxel
//! world is built, then hands the connection to a worker thread. The worker
//! joins the home realm, requests the block snapshot and pumps packets both
//! ways; the Bevy side only ever touches [`NetHandle`].
//!
//! This module is deliberately renderer-agnostic: events carry plain arrays
//! instead of Bevy types so the packet translation stays unit-testable.
//! It also owns the coordinate conversion: wire positions are unsigned
//! (x/z wrap modulo the realm size, y caps — see [`RealmBounds`]) while the
//! game side works in signed local coordinates.

mod bounds;
mod wire;
mod worker;

pub use bounds::RealmBounds;
pub(crate) use wire::ProgressBuffer;

use std::io::Read;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde_json::{Value, json};

use crate::inventory::Inventory;
use crate::protocol::codec::PacketCodec;

use worker::{Worker, is_timeout, send, tls_connect};

pub const SERVER_HOST: &str = "pebbleworlds.com";
pub const SERVER_PORT: u16 = 28443;
/// Current server build. The server answered a `hello` carrying `2026121207`
/// with `{"type":"update_required","build":2026121602}` (verified 2026-12-18);
/// the wire schema here was captured against `2026121207` and is assumed
/// unchanged until a fresh capture proves otherwise.
pub const BUILD: u64 = 2026121602;
pub const PROTOCOL_VERSION: u64 = 4;
/// Horizontal wrap size observed on account `qwen`'s home realm (2026-12-14).
/// Other accounts and other realms wrap at different limits and no packet
/// announces them — override with `--world-size`.
pub const DEFAULT_WORLD_SIZE: i32 = 384;

const READ_TIMEOUT: Duration = Duration::from_millis(50);
/// rustls completes the TLS handshake inside the first write, which reads
/// the server's reply; 50 ms (the worker-loop timeout) is too tight for that.
const HANDSHAKE_READ_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const PING_INTERVAL: Duration = Duration::from_secs(5);

/// Everything the caller needs to build the world from `welcome`.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub player_id: String,
    pub player_name: String,
    pub home_seed: u64,
    pub home_terrain: u64,
    /// The `reconnect` token returned by the server; may differ from the one
    /// we sent (rotation) and should be persisted when it does.
    pub reconnect: String,
}

/// Commands flowing from the game to the network worker.
#[derive(Debug, Clone)]
pub enum NetCommand {
    /// Upload a local block edit as wire `state` (0 = air).
    Edit { position: [i32; 3], state: u16 },
    /// Periodic movement report, including the packed `motion` u64 (pose,
    /// pitch and flying/swimming flags — see [`crate::pose`]).
    Pose {
        position: [f32; 3],
        yaw: f32,
        motion: u64,
    },
    /// Send a chat line (wire type `channel_chat`, see [`chat_packet`]).
    Chat { text: String },
    /// Send a raw JSON packet verbatim (Lua `pebble.send_packet`).
    Raw(Value),
    /// Join another realm on the existing connection (`/dim`, `/home`).
    JoinRealm(JoinRealm),
    /// Join a dimension realm by its key (`/realm <name>`).
    JoinRealmKey(String),
    /// Ask for the profile again (`get_progress`).
    RequestProgress,
    /// Announce departure (the worker then closes the session).
    Leave,
    /// Close without waiting for anything.
    Shutdown,
}

/// One chat line relayed by the server (`styled_chat`, plain `chat`,
/// `supporter_chat` or a server → client `channel_chat`).
///
/// The server echoes the client's own messages back in this same shape, so the
/// game must not render a local copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub from_id: String,
    pub from_name: String,
    pub text: String,
    /// `channel_chat.global`: true for the global channel, false for world.
    /// The plain `chat` form omits it; the server then means global.
    pub global: bool,
    /// `channel_chat.friends`: friends-only channel.
    pub friends: bool,
    pub look: u64,
    /// `from.realm.kind` (`home`, `hall`, `dimension`) — the realm the sender
    /// was standing in, which is not necessarily the one we joined.
    pub realm: Option<String>,
}

/// One player in the server roster (`roster` S→C).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterPlayer {
    pub id: String,
    pub name: String,
    /// `realm.kind` they are currently in (`home`, `hall`, `dimension`).
    pub realm: Option<String>,
    /// `realm.key` for dimensions or `realm.owner` for homes.
    pub realm_key: Option<String>,
}

/// One dimension listed by the server (`realms`, `dimension_directory`,
/// `dimension_entries`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmEntry {
    pub key: String,
    pub title: String,
}

/// One player's pose relayed in `poses` / `poses_moving`.
///
/// The server sends the players standing in the joined realm (approximately
/// 20 Hz); `position` is already converted to local signed coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerPose {
    pub id: String,
    pub position: [f32; 3],
    pub yaw: f32,
    /// Parallel `motions` entry from `poses_moving`, when the server sends it.
    pub motion: Option<u64>,
}

/// Events flowing from the network worker to the game.
#[derive(Debug, Clone, PartialEq)]
pub enum NetEvent {
    Joined {
        terrain: u64,
        revision: u64,
        editable: bool,
        /// `realm.kind` we ended up in (`home`, `hall`, `dimension`); used to
        /// label chat from other realms.
        realm: Option<String>,
        /// `realm.key` for dimensions or `realm.owner` for homes.
        realm_key: Option<String>,
    },
    Snapshot {
        revision: u64,
        /// Decoded edits as `(local position, wire state)` — the record's
        /// unsigned wire coordinates are unwrapped through [`RealmBounds`].
        cells: Vec<([i32; 3], u16)>,
        complete: bool,
    },
    BlocksChanged {
        revision: u64,
        edits: Vec<([i32; 3], u16)>,
    },
    /// A chat line, including the echo of our own messages.
    Chat(ChatMessage),
    /// A sender-less server line: join/leave notices, deaths, announcements.
    Notice(String),
    /// Poses of the players in the joined realm.
    Poses(Vec<PlayerPose>),
    /// Name colours from `name_styles` as `(player id, style name)`.
    NameStyles(Vec<(String, String)>),
    /// Dimension directory entries learned from the server.
    RealmDirectory(Vec<RealmEntry>),
    /// Every player connected to the server (`roster`).
    Roster(Vec<RosterPlayer>),
    /// Item stacks parsed out of the reassembled `progress` profile.
    Inventory(Inventory),
    /// The server answered `get_progress` with its empty sentinel
    /// (`total: 0`): a new account with no saved profile yet.
    InventoryEmpty,
    Error(String),
    Disconnected(String),
}

/// Game-facing handle: a command sender and an event receiver.
pub struct NetHandle {
    commands: Mutex<Sender<NetCommand>>,
    events: Mutex<Receiver<NetEvent>>,
}

impl NetHandle {
    pub fn send(&self, command: NetCommand) {
        // The worker only stops on channel closure or connection loss, both of
        // which surface as events; a dropped receiver here is harmless.
        let _ = self.commands.lock().expect("command channel").send(command);
    }

    /// Move every pending event into `out`.
    pub fn drain(&self, out: &mut Vec<NetEvent>) {
        let events = self.events.lock().expect("event channel");
        while let Ok(event) = events.try_recv() {
            out.push(event);
        }
    }
}

/// Load the reconnect token from `$PEBBLE_RECONNECT` or `./reconnect_token`.
pub fn load_token() -> anyhow::Result<String> {
    let raw = match std::env::var("PEBBLE_RECONNECT") {
        Ok(token) => token,
        Err(_) => std::fs::read_to_string("reconnect_token").context(
            "reading ./reconnect_token (put the 64-hex reconnect token there, \
             or set PEBBLE_RECONNECT)",
        )?,
    };
    let token = raw.trim().to_owned();
    if token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(token)
    } else {
        bail!(
            "reconnect token must be 64 hex characters, found {} characters",
            token.len()
        )
    }
}

/// Which realm a session joins after `welcome`.
///
/// Chat is delivered per realm (see PROTOCOL.md, "Chat"), so a home session
/// only hears players standing in that same home world. Joining the hall is
/// how this client watches the public conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinRealm {
    /// The account's own home world (editable, default).
    Home,
    /// The shared hall (not editable).
    Hall,
}

impl JoinRealm {
    /// The wire `realm` object used by `join` (and by `edit_blocks`).
    pub fn packet(self, player_id: &str) -> Value {
        match self {
            JoinRealm::Home => json!({ "kind": "home", "owner": player_id }),
            JoinRealm::Hall => json!({ "kind": "hall" }),
        }
    }
}

/// Connect, complete the handshake, join `realm` and start the worker.
///
/// Returns once `welcome` has arrived, because that is where the world seed
/// comes from. Any frames the server already pushed (lobby state, `joined`,
/// the snapshot) are buffered and processed by the worker. `bounds` are the
/// coordinate bounds of the realm being joined (no packet announces them).
pub fn connect(
    name: &str,
    token: &str,
    bounds: RealmBounds,
    realm: JoinRealm,
) -> anyhow::Result<(SessionInfo, NetHandle)> {
    let mut stream = tls_connect()?;
    let mut codec = PacketCodec::new();

    send(
        &mut stream,
        &json!({
            "type": "hello",
            "version": PROTOCOL_VERSION,
            "name": name,
            "invite": null,
            "reconnect": token,
            "build": BUILD,
        }),
    )?;

    let mut buffer = [0u8; 16 * 1024];
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;

    let welcome = 'handshake: loop {
        while let Some(packet) = codec
            .decode::<Value>()
            .map_err(|err| anyhow::anyhow!("{err:?}"))?
        {
            match packet["type"].as_str() {
                Some("welcome") => break 'handshake packet,
                Some("error") => bail!("server rejected hello: {}", packet["message"]),
                Some("update_required") => bail!("server requires another build: {packet}"),
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            bail!("timed out waiting for welcome");
        }
        match stream.read(&mut buffer) {
            Ok(0) => bail!("server closed the connection during handshake"),
            Ok(read) => codec.feed(&buffer[..read]),
            Err(err) if is_timeout(&err) => {}
            Err(err) => return Err(err).context("reading handshake"),
        }
    };

    let info = SessionInfo {
        player_id: welcome["player"]["id"]
            .as_str()
            .context("welcome.player.id missing")?
            .to_owned(),
        player_name: welcome["player"]["name"]
            .as_str()
            .unwrap_or(name)
            .to_owned(),
        home_seed: welcome["home_seed"]
            .as_u64()
            .context("welcome.home_seed missing")?,
        home_terrain: welcome["home_terrain"].as_u64().unwrap_or(0),
        reconnect: welcome["reconnect"].as_str().unwrap_or(token).to_owned(),
    };

    // Ask for the realm directory so `/realm <name>` can resolve titles.
    send(&mut stream, &json!({ "type": "list_realms" }))?;
    let realm = realm.packet(&info.player_id);
    send(&mut stream, &json!({ "type": "join", "realm": realm }))?;

    // Handshake is done; tighten the read timeout for the worker's idle loop.
    stream
        .get_mut()
        .set_read_timeout(Some(READ_TIMEOUT))
        .context("switching to worker read timeout")?;

    let (command_tx, command_rx) = channel::<NetCommand>();
    let (event_tx, event_rx) = channel::<NetEvent>();

    let worker = Worker {
        realm,
        player_id: info.player_id.clone(),
        joined: false,
        bounds,
        progress: ProgressBuffer::default(),
    };
    std::thread::Builder::new()
        .name("pebble-net".into())
        .spawn(move || worker.run(stream, codec, command_rx, event_tx))
        .context("spawning network worker")?;

    Ok((
        info,
        NetHandle {
            commands: Mutex::new(command_tx),
            events: Mutex::new(event_rx),
        },
    ))
}

#[cfg(test)]
mod tests;
