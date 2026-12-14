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

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};

use crate::protocol::cells;
use crate::protocol::codec::PacketCodec;

pub const SERVER_HOST: &str = "pebbleworlds.com";
pub const SERVER_PORT: u16 = 28443;
pub const BUILD: u64 = 2026121207;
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

type LiveStream = StreamOwned<ClientConnection, TcpStream>;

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

/// Wire coordinate bounds for the joined realm.
///
/// Wire positions never carry a negative component: `x`/`z` wrap modulo the
/// realm's size and `y` is capped. **No packet announces the bounds** — they
/// differ per realm, per dimension and even per account (observed: `qwen`'s
/// home realm wraps at 384 while another account can walk past that limit),
/// so the caller supplies them (`--world-size`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealmBounds {
    /// Horizontal wrap size: wire x lives in `0..size_x`, z in `0..size_z`.
    pub size_x: i32,
    pub size_z: i32,
    /// Inclusive vertical cap; y clamps, never wraps.
    pub max_y: i32,
}

impl RealmBounds {
    /// Square horizontal bounds with the observed y cap of 128.
    pub const fn square(size: i32) -> Self {
        Self {
            size_x: size,
            size_z: size,
            max_y: 128,
        }
    }

    /// Local signed position → wire position.
    ///
    /// Returns `None` when `y` is outside `0..=max_y`: the wire cannot
    /// represent it, so the edit is dropped rather than sent to a wrong cell.
    fn to_wire(self, position: [i32; 3]) -> Option<[i32; 3]> {
        if !(0..=self.max_y).contains(&position[1]) {
            return None;
        }
        Some([
            position[0].rem_euclid(self.size_x),
            position[1],
            position[2].rem_euclid(self.size_z),
        ])
    }

    /// Wire position → local signed position.
    ///
    /// Values past half the wrap are mapped negative, so a cell cluster stays
    /// contiguous around the origin instead of jumping across the world.
    fn from_wire(self, position: [i32; 3]) -> [i32; 3] {
        [
            unwrap_axis(position[0], self.size_x),
            position[1],
            unwrap_axis(position[2], self.size_z),
        ]
    }

    /// Local pose → wire pose: horizontal wrap, vertical clamp.
    fn pose_to_wire(self, position: [f32; 3]) -> [f32; 3] {
        [
            position[0].rem_euclid(self.size_x as f32),
            position[1].clamp(0.0, self.max_y as f32),
            position[2].rem_euclid(self.size_z as f32),
        ]
    }
}

/// Map a wire axis value into the signed range around the origin.
fn unwrap_axis(value: i32, size: i32) -> i32 {
    if value >= size / 2 {
        value - size
    } else {
        value
    }
}

/// Commands flowing from the game to the network worker.
#[derive(Debug, Clone, Copy)]
pub enum NetCommand {
    /// Upload a local block edit as wire `state` (0 = air).
    Edit { position: [i32; 3], state: u16 },
    /// Periodic movement report.
    Pose { position: [f32; 3], yaw: f32 },
    /// Announce departure (the worker then closes the session).
    Leave,
    /// Close without waiting for anything.
    Shutdown,
}

/// Events flowing from the network worker to the game.
#[derive(Debug, Clone, PartialEq)]
pub enum NetEvent {
    Joined {
        terrain: u64,
        revision: u64,
        editable: bool,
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

/// Connect, complete the handshake, join the home realm and start the worker.
///
/// Returns once `welcome` has arrived, because that is where the world seed
/// comes from. Any frames the server already pushed (lobby state, `joined`,
/// the snapshot) are buffered and processed by the worker. `bounds` are the
/// coordinate bounds of the realm being joined (no packet announces them).
pub fn connect(
    name: &str,
    token: &str,
    bounds: RealmBounds,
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

    let realm = json!({ "kind": "home", "owner": info.player_id });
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
        joined: false,
        bounds,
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

/// Build the `edit_blocks` packet from **wire** coordinates
/// (shape regression-tested against capture).
pub fn edit_packet(realm: &Value, position: [i32; 3], state: u16) -> Value {
    json!({
        "type": "edit_blocks",
        "realm": realm,
        "edits": [{ "position": position, "state": state }],
    })
}

/// Build the `pose_motion` packet from **wire** coordinates.
pub fn pose_packet(position: [f32; 3], yaw: f32) -> Value {
    json!({
        "type": "pose_motion",
        "position": position,
        "yaw": yaw,
        // `motion` is a u64 whose semantics are not reversed; the server has
        // never validated it in captures, so we send 0.
        "motion": 0,
    })
}

/// Translate a server packet into a client event. `None` means "ignore".
///
/// Positions are unwrapped from wire space into signed local coordinates
/// using `bounds`.
fn translate(packet: &Value, bounds: RealmBounds) -> Option<NetEvent> {
    match packet["type"].as_str()? {
        "joined" => Some(NetEvent::Joined {
            terrain: packet["terrain"].as_u64()?,
            revision: packet["revision"].as_u64()?,
            editable: packet["editable"].as_bool().unwrap_or(false),
        }),
        "block_snapshot_cells" => {
            let decoded = cells::decode_base64(packet["cells"].as_str()?).ok()?;
            Some(NetEvent::Snapshot {
                revision: packet["revision"].as_u64()?,
                cells: decoded
                    .into_iter()
                    .map(|cell| {
                        (
                            bounds.from_wire([cell.x as i32, cell.y as i32, cell.z as i32]),
                            cell.state,
                        )
                    })
                    .collect(),
                complete: packet["complete"].as_bool().unwrap_or(false),
            })
        }
        "blocks_changed" => Some(NetEvent::BlocksChanged {
            revision: packet["revision"].as_u64()?,
            edits: packet["edits"]
                .as_array()?
                .iter()
                .filter_map(|edit| {
                    let position = bounds.from_wire(position3(&edit["position"])?);
                    Some((position, edit["state"].as_u64()? as u16))
                })
                .collect(),
        }),
        "error" => Some(NetEvent::Error(
            packet["message"]
                .as_str()
                .unwrap_or("unknown server error")
                .to_owned(),
        )),
        _ => None,
    }
}

fn position3(value: &Value) -> Option<[i32; 3]> {
    let array = value.as_array()?;
    Some([
        array.first()?.as_i64()? as i32,
        array.get(1)?.as_i64()? as i32,
        array.get(2)?.as_i64()? as i32,
    ])
}

fn tls_connect() -> anyhow::Result<LiveStream> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();

    let tcp = TcpStream::connect((SERVER_HOST, SERVER_PORT)).context("connecting to server")?;
    tcp.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))?;
    tcp.set_write_timeout(Some(WRITE_TIMEOUT))?;

    let server_name = SERVER_HOST.to_owned().try_into()?;
    let connection = ClientConnection::new(Arc::new(config), server_name)?;
    Ok(StreamOwned::new(connection, tcp))
}

fn send(stream: &mut LiveStream, packet: &Value) -> anyhow::Result<()> {
    let encoded = PacketCodec::encode(packet).map_err(|err| anyhow::anyhow!("{err:?}"))?;
    // `write_all` can surface WouldBlock while rustls reads handshake or
    // key-update data internally; retry until the deadline.
    let deadline = Instant::now() + WRITE_TIMEOUT;
    loop {
        match stream.write_all(&encoded) {
            Ok(()) => return Ok(()),
            Err(err) if is_timeout(&err) => {
                if Instant::now() >= deadline {
                    return Err(err).context("sending packet");
                }
            }
            Err(err) => return Err(err).context("sending packet"),
        }
    }
}

fn is_timeout(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

struct Worker {
    /// Realm for outbound requests; refreshed from the server's `joined` echo.
    realm: Value,
    joined: bool,
    /// Coordinate bounds of the joined realm (supplied by the caller).
    bounds: RealmBounds,
}

impl Worker {
    fn run(
        mut self,
        mut stream: LiveStream,
        mut codec: PacketCodec,
        commands: Receiver<NetCommand>,
        events: Sender<NetEvent>,
    ) {
        match self.session(&mut stream, &mut codec, &commands, &events) {
            Ok(()) => {}
            Err(err) => {
                let _ = events.send(NetEvent::Disconnected(format!("{err:#}")));
            }
        }
    }

    fn session(
        &mut self,
        stream: &mut LiveStream,
        codec: &mut PacketCodec,
        commands: &Receiver<NetCommand>,
        events: &Sender<NetEvent>,
    ) -> anyhow::Result<()> {
        let mut buffer = [0u8; 16 * 1024];
        let mut ping_nonce = 0u64;
        let mut last_ping = Instant::now();

        loop {
            // Outbound: drain everything the game has queued.
            loop {
                match commands.try_recv() {
                    Ok(NetCommand::Edit { position, state }) => {
                        if self.joined {
                            // y outside the realm's cap has no wire
                            // representation; drop the upload rather than
                            // sending it to a different cell.
                            if let Some(wire) = self.bounds.to_wire(position) {
                                send(stream, &edit_packet(&self.realm, wire, state))?;
                            }
                        }
                    }
                    Ok(NetCommand::Pose { position, yaw }) => {
                        if self.joined {
                            let wire = self.bounds.pose_to_wire(position);
                            send(stream, &pose_packet(wire, yaw))?;
                        }
                    }
                    Ok(NetCommand::Leave) | Ok(NetCommand::Shutdown) => {
                        let _ = send(stream, &json!({ "type": "leaving", "why": "title" }));
                        return Ok(());
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        // The game dropped its handle: this is a shutdown.
                        let _ = send(stream, &json!({ "type": "leaving", "why": "title" }));
                        return Ok(());
                    }
                }
            }

            // Inbound: one read, then drain every complete frame.
            match stream.read(&mut buffer) {
                Ok(0) => bail!("server closed the connection"),
                Ok(read) => codec.feed(&buffer[..read]),
                Err(err) if is_timeout(&err) => {}
                Err(err) => return Err(err).context("reading from server"),
            }
            while let Some(packet) = codec
                .decode::<Value>()
                .map_err(|err| anyhow::anyhow!("{err:?}"))?
            {
                self.on_packet(&packet, stream, events)?;
            }

            // Keepalive. Captured clients ping well under this interval;
            // five seconds of idle is safe and cheap.
            if last_ping.elapsed() >= PING_INTERVAL {
                ping_nonce = ping_nonce.wrapping_add(1);
                send(stream, &json!({ "type": "ping", "nonce": ping_nonce }))?;
                last_ping = Instant::now();
            }
        }
    }

    fn on_packet(
        &mut self,
        packet: &Value,
        stream: &mut LiveStream,
        events: &Sender<NetEvent>,
    ) -> anyhow::Result<()> {
        match packet["type"].as_str() {
            Some("joined") => {
                if let Some(realm) = packet.get("realm") {
                    self.realm = realm.clone();
                }
                self.joined = true;
                send(
                    stream,
                    &json!({ "type": "get_block_snapshot", "realm": self.realm }),
                )?;
                if let Some(event) = translate(packet, self.bounds) {
                    let _ = events.send(event);
                }
            }
            Some("update_required") => {
                bail!("server requires another build: {packet}")
            }
            _ => {
                if let Some(event) = translate(packet, self.bounds) {
                    let _ = events.send(event);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Square home-realm bounds used by the translation tests.
    const TEST_BOUNDS: RealmBounds = RealmBounds::square(384);

    #[test]
    fn edit_packet_matches_capture() {
        // The official client's own edit from `logs/join.log` (build 2026121207).
        let realm = json!({"kind": "home", "owner": "eed1cd235b5fd2ad93d148ea7a4fbeb1"});
        let expected = json!({
            "type": "edit_blocks",
            "realm": {"kind": "home", "owner": "eed1cd235b5fd2ad93d148ea7a4fbeb1"},
            "edits": [{"position": [62, 67, 158], "state": 3206}]
        });
        assert_eq!(edit_packet(&realm, [62, 67, 158], 3206), expected);
    }

    #[test]
    fn translates_joined_packet() {
        let packet = json!({
            "type": "joined",
            "realm": {"kind": "home", "owner": "abc"},
            "seed": 123,
            "terrain": 9,
            "revision": 42,
            "editable": true
        });
        match translate(&packet, TEST_BOUNDS) {
            Some(NetEvent::Joined {
                terrain,
                revision,
                editable,
            }) => assert_eq!((terrain, revision, editable), (9, 42, true)),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn translates_blocks_changed_packet() {
        let packet = json!({
            "type": "blocks_changed",
            "realm": {"kind": "home", "owner": "abc"},
            "revision": 30,
            "by": "abc",
            "edits": [
                {"position": [62, 67, 158], "state": 3206},
                {"position": [62, 68, 158], "state": 3222}
            ]
        });
        match translate(&packet, TEST_BOUNDS) {
            Some(NetEvent::BlocksChanged { revision, edits }) => {
                assert_eq!(revision, 30);
                assert_eq!(
                    edits,
                    vec![([62, 67, 158], 3206u16), ([62, 68, 158], 3222u16)]
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn translates_empty_snapshot() {
        let packet = json!({
            "type": "block_snapshot_cells",
            "realm": {"kind": "home", "owner": "abc"},
            "revision": 29,
            "cells": "",
            "complete": true
        });
        match translate(&packet, TEST_BOUNDS) {
            Some(NetEvent::Snapshot {
                revision,
                cells,
                complete,
            }) => {
                assert_eq!(revision, 29);
                assert!(cells.is_empty());
                assert!(complete);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn snapshot_with_invalid_base64_is_ignored() {
        let packet = json!({
            "type": "block_snapshot_cells",
            "revision": 29,
            "cells": "!!!",
            "complete": true
        });
        assert!(translate(&packet, TEST_BOUNDS).is_none());
    }

    #[test]
    fn extracts_server_error() {
        let packet = json!({"type": "error", "message": "too fast"});
        assert_eq!(
            translate(&packet, TEST_BOUNDS),
            Some(NetEvent::Error("too fast".to_owned()))
        );
    }

    #[test]
    fn ignores_heartbeats_and_presence() {
        assert!(translate(&json!({"type": "pong", "nonce": 7}), TEST_BOUNDS).is_none());
        assert!(
            translate(
                &json!({
                    "type": "poses_moving",
                    "players": [{"id": "x", "position": [1.0, 65.0, 2.0], "yaw": 0.0}],
                    "motions": [0]
                }),
                TEST_BOUNDS
            )
            .is_none()
        );
        assert!(translate(&json!({"type": "clock", "clock": {}}), TEST_BOUNDS).is_none());
    }

    #[test]
    fn home_bounds_wrap_horizontally_and_cap_y() {
        let bounds = RealmBounds::square(384);
        // Outbound: negatives wrap into 0..384, y outside the cap is dropped.
        assert_eq!(bounds.to_wire([-1, 65, 384]), Some([383, 65, 0]));
        assert_eq!(bounds.to_wire([62, 67, 158]), Some([62, 67, 158]));
        assert_eq!(bounds.to_wire([0, 0, 0]), Some([0, 0, 0]));
        assert_eq!(bounds.to_wire([0, 129, 0]), None, "y above the cap");
        assert_eq!(bounds.to_wire([0, -1, 0]), None, "y below zero");
        // Inbound: past half the wrap maps negative, keeping clusters near
        // the origin contiguous.
        assert_eq!(bounds.from_wire([383, 65, 0]), [-1, 65, 0]);
        assert_eq!(bounds.from_wire([380, 65, 193]), [-4, 65, -191]);
        assert_eq!(bounds.from_wire([191, 64, 192]), [191, 64, -192]);
    }

    #[test]
    fn wire_roundtrip_is_identity_within_one_wrap() {
        let bounds = RealmBounds::square(384);
        for x in -192..192 {
            for z in [-192, -1, 0, 5, 191] {
                let wire = bounds.to_wire([x, 64, z]).expect("y in range");
                assert_eq!(bounds.from_wire(wire), [x, 64, z], "x={x} z={z}");
            }
        }
    }

    #[test]
    fn pose_wraps_horizontally_and_clamps_y() {
        let bounds = RealmBounds::square(384);
        assert_eq!(
            bounds.pose_to_wire([-0.5, 140.0, 383.5]),
            [383.5, 128.0, 383.5]
        );
        assert_eq!(
            bounds.pose_to_wire([62.25, 67.0, 158.5]),
            [62.25, 67.0, 158.5]
        );
    }

    #[test]
    fn translates_positions_through_bounds() {
        let packet = json!({
            "type": "blocks_changed",
            "revision": 7,
            "edits": [{"position": [383, 65, 0], "state": 3206}]
        });
        match translate(&packet, RealmBounds::square(384)) {
            Some(NetEvent::BlocksChanged { revision, edits }) => {
                assert_eq!(revision, 7);
                assert_eq!(edits, vec![([-1, 65, 0], 3206u16)]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn snapshot_cells_unwrap_record_coordinates() {
        // One record {x: 383, z: 0, y: 65, state: 3206} in base64 — locks the
        // (x, z, y) record order against the [x, y, z] position triple.
        let packet = json!({
            "type": "block_snapshot_cells",
            "realm": {"kind": "home", "owner": "abc"},
            "revision": 3,
            "cells": "fwEAAEGGDA==",
            "complete": true
        });
        match translate(&packet, RealmBounds::square(384)) {
            Some(NetEvent::Snapshot { cells, .. }) => {
                assert_eq!(cells, vec![([-1, 65, 0], 3206u16)]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    /// End-to-end check of the production path used by `--online`:
    /// [`connect`] -> worker -> `joined` -> snapshot events -> `pose` -> `Leave`.
    ///
    /// Runs against the live server; run it alone (the token only supports one
    /// session at a time). `--name` equivalent: the account the token belongs
    /// to, which is `qwen` for `./reconnect_token`.
    #[test]
    #[ignore = "Requires an internet connection and the official Pebble server"]
    fn session_connects_joins_and_streams_snapshot() -> anyhow::Result<()> {
        let token = load_token()?;
        let (info, handle) = connect("qwen", &token, RealmBounds::square(384))?;
        assert!(!info.player_id.is_empty(), "welcome without a player id");
        assert_eq!(info.player_name, "qwen", "welcome echoed another name");

        let deadline = Instant::now() + Duration::from_secs(15);
        let mut pending = Vec::new();
        let mut joined = false;
        let mut snapshot = false;

        while !(joined && snapshot) {
            pending.clear();
            handle.drain(&mut pending);
            for event in &pending {
                match event {
                    NetEvent::Joined {
                        terrain, editable, ..
                    } => {
                        joined = true;
                        println!("joined home realm (terrain {terrain}, editable {editable})");
                        assert!(*editable, "home realm is not editable");
                        // Exercise the outbound pose path while we are here.
                        handle.send(NetCommand::Pose {
                            position: [0.5, 70.0, 0.5],
                            yaw: 0.0,
                        });
                    }
                    NetEvent::Snapshot {
                        revision,
                        cells,
                        complete,
                    } => {
                        snapshot = true;
                        println!("snapshot revision {revision} -> {} cells", cells.len());
                        assert!(*complete, "paged snapshots are not handled");
                    }
                    NetEvent::Error(message) => anyhow::bail!("server error: {message}"),
                    NetEvent::Disconnected(message) => anyhow::bail!("disconnected: {message}"),
                    NetEvent::BlocksChanged { revision, .. } => {
                        println!("unexpected live edit at revision {revision}");
                    }
                }
            }
            if Instant::now() >= deadline {
                anyhow::bail!("timed out: joined={joined} snapshot={snapshot}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        handle.send(NetCommand::Leave);
        println!("session verified live: handshake, join, snapshot and pose all flow");
        Ok(())
    }
}
