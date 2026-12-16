use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::inventory::Inventory;

use super::wire::{CHAT_LOOK, ProgressBuffer, chat_packet, edit_packet, translate};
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

/// The hall's `joined` (captured live) has no `terrain` and `seed: null`;
/// it must still become an event, otherwise a hall session looks dead.
#[test]
fn translates_hall_joined_packet() {
    let packet = json!({
        "type": "joined",
        "editable": false,
        "realm": {"kind": "hall"},
        "revision": 1351,
        "seed": null
    });
    match translate(&packet, TEST_BOUNDS) {
        Some(NetEvent::Joined {
            terrain,
            revision,
            editable,
        }) => assert_eq!((terrain, revision, editable), (0, 1351, false)),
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
fn chat_packet_matches_capture() {
    // The official client's only chat frame in the 2026-12-15 capture.
    let expected = json!({
        "type": "channel_chat",
        "text": "hello test",
        "global": true,
        "look": 223884289
    });
    assert_eq!(chat_packet("hello test", 223884289), expected);
    assert_eq!(
        chat_packet("hi", CHAT_LOOK),
        json!({"type": "channel_chat", "text": "hi", "global": true, "look": 0})
    );
}

#[test]
fn join_realm_packets_match_capture() {
    // Captured `join` realms (logs/join.log, packets.log).
    assert_eq!(
        JoinRealm::Home.packet("eed1cd235b5fd2ad93d148ea7a4fbeb1"),
        json!({"kind": "home", "owner": "eed1cd235b5fd2ad93d148ea7a4fbeb1"})
    );
    assert_eq!(JoinRealm::Hall.packet("ignored"), json!({"kind": "hall"}));
}

#[test]
fn translates_poses_into_local_coordinates() {
    let packet = json!({
        "type": "poses",
        "players": [
            {"id": "abc", "position": [383.5, 65.0, 0.5], "yaw": 1.25},
            {"id": "def", "position": [42.5, 65.0, 158.5], "yaw": -0.5}
        ]
    });
    assert_eq!(
        translate(&packet, TEST_BOUNDS),
        Some(NetEvent::Poses(vec![
            PlayerPose {
                id: "abc".to_owned(),
                position: [-0.5, 65.0, 0.5],
                yaw: 1.25,
            },
            PlayerPose {
                id: "def".to_owned(),
                position: [42.5, 65.0, 158.5],
                yaw: -0.5,
            },
        ]))
    );

    // `poses_moving` carries the same `players` plus a parallel `motions`.
    let moving = json!({
        "type": "poses_moving",
        "players": [{"id": "abc", "position": [42.33113, 65.0, 64.88659],
                     "yaw": 0.008646011}],
        "motions": [6650690785268793345u64]
    });
    match translate(&moving, TEST_BOUNDS) {
        Some(NetEvent::Poses(poses)) => {
            assert_eq!(poses.len(), 1);
            assert_eq!(poses[0].id, "abc");
            assert!((poses[0].position[0] - 42.33113).abs() < 1e-4);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Idle realms send empty lists ~20 Hz; they must not wake the game.
    assert_eq!(
        translate(&json!({"type": "poses", "players": []}), TEST_BOUNDS),
        None
    );
}

#[test]
fn translates_styled_chat_echo() {
    let packet = json!({
        "type": "styled_chat",
        "from": {"id": "eed1cd235b5fd2ad93d148ea7a4fbeb1", "name": "qwen",
                 "realm": {"kind": "hall"}},
        "text": "hello test",
        "global": true,
        "look": 223884289
    });
    assert_eq!(
        translate(&packet, TEST_BOUNDS),
        Some(NetEvent::Chat(ChatMessage {
            from_id: "eed1cd235b5fd2ad93d148ea7a4fbeb1".to_owned(),
            from_name: "qwen".to_owned(),
            text: "hello test".to_owned(),
            global: true,
            look: 223884289,
        }))
    );
}

#[test]
fn translates_plain_chat_packet() {
    // Shape observed live (2026-12-15) from a client that only joins and
    // poses: no `global`, `look` or `style` fields.
    let packet = json!({
        "type": "chat",
        "from": {"id": "eed1cd235b5fd2ad93d148ea7a4fbeb1", "name": "qwen",
                 "realm": {"kind": "hall"}},
        "text": "pebble probe"
    });
    assert_eq!(
        translate(&packet, TEST_BOUNDS),
        Some(NetEvent::Chat(ChatMessage {
            from_id: "eed1cd235b5fd2ad93d148ea7a4fbeb1".to_owned(),
            from_name: "qwen".to_owned(),
            text: "pebble probe".to_owned(),
            global: true,
            look: 0,
        }))
    );
}

#[test]
fn translates_name_styles() {
    let packet = json!({
        "type": "name_styles",
        "players": [
            {"id": "dc35bad8fadd01b63f0f6f75f44bd859", "style": "gold"},
            {"id": "no-style"}
        ]
    });
    assert_eq!(
        translate(&packet, TEST_BOUNDS),
        Some(NetEvent::NameStyles(vec![(
            "dc35bad8fadd01b63f0f6f75f44bd859".to_owned(),
            "gold".to_owned()
        )]))
    );
}

/// Test-only base64 encoder: production code only ever decodes.
fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = ((chunk[0] as u32) << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn gzip_profile(profile: &Value) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(profile.to_string().as_bytes()).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn assembles_progress_pages_into_inventory() {
    let profile = json!({
        "inventory": {
            "main": [{"data": 0, "id": 347, "n": 34}],
            "sel": 2,
            "coins": 5,
            "next_id": 9,
            "containers": {}
        },
        "arts": []
    });
    let gzip = gzip_profile(&profile);
    // Page boundaries need not align with anything; the decoder just
    // concatenates the bytes.
    let pages: Vec<String> = gzip.chunks(7).map(base64_encode).collect();
    let total = pages.len() as u64;
    assert!(total > 1, "fixture must span several pages");

    let mut buffer = ProgressBuffer::default();
    // Deliver in reverse so completion must wait for index 0.
    for (index, page) in pages.iter().enumerate().rev() {
        let packet = json!({
            "type": "progress",
            "index": index as u64,
            "total": total,
            "data": page
        });
        let decoded = buffer.push(&packet);
        if index > 0 {
            assert!(decoded.is_none(), "completed before page 0 arrived");
            continue;
        }
        let profile = decoded.expect("last page completes").expect("valid gzip");
        let inventory = Inventory::from_profile(&profile).expect("profile has inventory");
        assert_eq!(inventory.selected, 2);
        assert_eq!(inventory.coins, 5);
        assert_eq!(inventory.next_id, 9);
        assert_eq!(inventory.item_count(), 1);
        assert_eq!(inventory.main[0].label(), "#347 x34");
    }
}

#[test]
fn rejects_corrupt_progress_payload() {
    let mut buffer = ProgressBuffer::default();
    let packet = json!({
        "type": "progress",
        "index": 0,
        "total": 1,
        "data": base64_encode(b"not gzip at all")
    });
    let decoded = buffer.push(&packet).expect("single page completes");
    assert!(decoded.is_err());
}

#[test]
fn ignores_heartbeats_and_presence() {
    assert!(translate(&json!({"type": "pong", "nonce": 7}), TEST_BOUNDS).is_none());
    // Empty presence frames are the common ~20 Hz traffic and stay ignored.
    assert!(
        translate(
            &json!({"type": "poses_moving", "players": [], "motions": []}),
            TEST_BOUNDS
        )
        .is_none()
    );
    assert!(translate(&json!({"type": "poses", "players": []}), TEST_BOUNDS).is_none());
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
    assert_eq!(
        bounds.pose_from_wire([383.5, 128.0, 383.5]),
        [-0.5, 128.0, -0.5]
    );
    assert_eq!(
        bounds.pose_from_wire([62.25, 67.0, 158.5]),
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
    let (info, handle) = connect("qwen", &token, RealmBounds::square(384), JoinRealm::Home)?;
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
                NetEvent::Chat(..)
                | NetEvent::Poses(..)
                | NetEvent::NameStyles(..)
                | NetEvent::Inventory(..) => {}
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

/// Live check of `--hall`: the server accepts the hall join and the realm
/// is not editable, so it is a read-only place to watch public chat.
#[test]
#[ignore = "Requires an internet connection and the official Pebble server"]
fn session_can_join_the_hall() -> anyhow::Result<()> {
    let token = load_token()?;
    let (_info, handle) = connect("qwen", &token, RealmBounds::square(384), JoinRealm::Hall)?;

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut pending = Vec::new();
    loop {
        pending.clear();
        handle.drain(&mut pending);
        for event in &pending {
            match event {
                NetEvent::Joined {
                    terrain,
                    revision,
                    editable,
                } => {
                    println!(
                        "joined hall (terrain {terrain}, revision {revision}, \
                         editable {editable})"
                    );
                    assert!(!*editable, "the hall reported editable");
                    handle.send(NetCommand::Leave);
                    return Ok(());
                }
                NetEvent::Error(message) => anyhow::bail!("server error: {message}"),
                NetEvent::Disconnected(message) => anyhow::bail!("disconnected: {message}"),
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for the hall join");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}
