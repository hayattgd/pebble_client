use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};

use crate::protocol;
use crate::protocol::codec::PacketCodec;

// ---------------------------------------------------------------------------
// Live protocol verification against the official server.
//
// `cargo test --release -- --ignored --nocapture cells`
//
// Requires internet. Reads the 64-hex reconnect token from the gitignored
// `reconnect_token` file at the repo root (account `qwen`); the server may
// rotate it per session — refresh that file from `welcome.reconnect` if the
// handshake is rejected. See AGENTS.md for the token sources.
// ---------------------------------------------------------------------------

#[cfg(test)]
const LIVE_NAME: &str = "qwen";
#[cfg(test)]
const LIVE_RECONNECT: &str = include_str!("../reconnect_token");

/// `include_str!` keeps the file's trailing newline; the wire token must be
/// exactly 64 hex characters, so trim at use sites.
#[cfg(test)]
fn live_token() -> &'static str {
    LIVE_RECONNECT.trim()
}
#[cfg(test)]
const LIVE_BUILD: u64 = 2026121207;
#[cfg(test)]
const LIVE_SERVER: &str = "pebbleworlds.com";
#[cfg(test)]
const LIVE_PORT: u16 = 28443;

#[cfg(test)]
type LiveStream = StreamOwned<ClientConnection, TcpStream>;

#[cfg(test)]
fn live_connect() -> anyhow::Result<LiveStream> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();

    let tcp = TcpStream::connect((LIVE_SERVER, LIVE_PORT))?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(10)))?;

    let server_name = LIVE_SERVER.to_owned().try_into()?;
    let connection = ClientConnection::new(Arc::new(config), server_name)?;

    Ok(StreamOwned::new(connection, tcp))
}

#[cfg(test)]
fn live_send(stream: &mut LiveStream, packet: &Value) -> anyhow::Result<()> {
    let encoded = PacketCodec::encode(packet).map_err(|err| anyhow::anyhow!("{err:?}"))?;
    stream.write_all(&encoded)?;
    Ok(())
}

/// Read frames until one of type `want` arrives, ignoring everything else.
///
/// Fails fast on `error`, `update_required` and `blocks_rejected`.
#[cfg(test)]
fn live_recv(
    stream: &mut LiveStream,
    codec: &mut PacketCodec,
    want: &str,
) -> anyhow::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut buffer = [0u8; 16 * 1024];

    loop {
        while let Some(packet) = codec
            .decode::<Value>()
            .map_err(|err| anyhow::anyhow!("{err:?}"))?
        {
            match packet["type"].as_str() {
                Some(kind) if kind == want => return Ok(packet),
                Some("error") => anyhow::bail!("server error: {packet}"),
                Some("update_required") => anyhow::bail!("server wants another build: {packet}"),
                Some("blocks_rejected") if want != "blocks_rejected" => {
                    anyhow::bail!("edit rejected: {packet}")
                }
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for {want}");
        }

        match stream.read(&mut buffer) {
            Ok(0) => anyhow::bail!("server closed the connection while waiting for {want}"),
            Ok(read) => codec.feed(&buffer[..read]),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Request the realm's block snapshot and decode its `cells` overlay.
#[cfg(test)]
fn live_snapshot(
    stream: &mut LiveStream,
    codec: &mut PacketCodec,
    realm: &Value,
) -> anyhow::Result<(u64, Vec<protocol::cells::Cell>)> {
    live_send(
        stream,
        &json!({"type": "get_block_snapshot", "realm": realm}),
    )?;

    let snapshot = live_recv(stream, codec, "block_snapshot_cells")?;

    assert_eq!(
        snapshot["realm"], *realm,
        "snapshot for another realm: {snapshot}"
    );
    assert_eq!(
        snapshot["complete"], true,
        "paged snapshots are not handled: {snapshot}"
    );

    let payload = snapshot["cells"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("snapshot has no cells: {snapshot}"))?;

    let bytes = protocol::cells::base64_decode(payload)
        .map_err(|err| anyhow::anyhow!("invalid cells base64: {err}"))?;
    let cells = protocol::cells::decode(&bytes)?;

    let revision = snapshot["revision"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("snapshot has no revision: {snapshot}"))?;

    println!(
        "snapshot revision {revision} -> {} cells ({} bytes)",
        cells.len(),
        bytes.len()
    );

    Ok((revision, cells))
}

#[cfg(test)]
fn sorted(cells: &[protocol::cells::Cell]) -> Vec<protocol::cells::Cell> {
    let mut sorted = cells.to_vec();
    sorted.sort_by_key(|cell| (cell.x, cell.z, cell.y));
    sorted
}

/// End-to-end check of the `cells` record layout against the live server:
/// handshake -> join -> snapshot -> edit one cell -> re-snapshot -> restore.
#[test]
#[ignore = "Requires an internet connection and the official Pebble server"]
fn verifies_cells_layout_against_live_server() -> anyhow::Result<()> {
    let mut stream = live_connect()?;
    let mut codec = PacketCodec::new();

    // --- handshake -------------------------------------------------------
    live_send(
        &mut stream,
        &json!({
            "type": "hello",
            "version": 4,
            "name": LIVE_NAME,
            "invite": null,
            "reconnect": live_token(),
            "build": LIVE_BUILD,
        }),
    )?;

    let welcome = live_recv(&mut stream, &mut codec, "welcome")?;
    assert_eq!(
        welcome["version"], 4,
        "unexpected protocol version: {welcome}"
    );

    let player_id = welcome["player"]["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("welcome has no player id: {welcome}"))?
        .to_owned();

    println!(
        "welcome: {} ({player_id}); reconnect rotated: {}",
        welcome["player"]["name"],
        welcome["reconnect"]
            .as_str()
            .is_some_and(|token| token != live_token()),
    );

    // --- join home -------------------------------------------------------
    let realm = json!({"kind": "home", "owner": player_id});

    live_send(&mut stream, &json!({"type": "join", "realm": realm}))?;

    let joined = live_recv(&mut stream, &mut codec, "joined")?;
    assert_eq!(joined["realm"], realm, "joined another realm: {joined}");
    assert_eq!(
        joined["seed"], welcome["home_seed"],
        "joined.seed != welcome.home_seed"
    );
    assert_eq!(
        joined["terrain"], welcome["home_terrain"],
        "joined.terrain != welcome.home_terrain"
    );
    assert_eq!(
        joined["editable"], true,
        "home realm is not editable: {joined}"
    );

    // --- baseline snapshot ------------------------------------------------
    let (base_revision, baseline) = live_snapshot(&mut stream, &mut codec, &realm)?;
    for cell in sorted(&baseline) {
        println!("  {cell:?}");
    }

    // --- edit one overlay cell and prove the record field order -----------
    let target = baseline
        .iter()
        .copied()
        .find(|cell| cell.x == 49 && cell.z == 172 && cell.y == 65)
        .or_else(|| {
            baseline
                .iter()
                .copied()
                .find(|cell| cell.x != cell.z && cell.state != 0)
        })
        .ok_or_else(|| anyhow::anyhow!("no usable overlay cell in {baseline:?}"))?;

    let test_state = if target.state == 3206 { 3202 } else { 3206 };
    // JSON positions are [x, y, z]; the record stores them as (x, z, y).
    let position = json!([target.x, target.y, target.z]);

    println!(
        "editing position {position}: state {} -> {test_state} (predicted record x={} z={} y={})",
        target.state, target.x, target.z, target.y,
    );

    live_send(
        &mut stream,
        &json!({
            "type": "edit_blocks",
            "realm": realm,
            "edits": [{"position": position, "state": test_state}],
        }),
    )?;

    let changed = live_recv(&mut stream, &mut codec, "blocks_changed")?;
    assert_eq!(
        changed["revision"].as_u64(),
        Some(base_revision + 1),
        "revision did not bump: {changed}"
    );
    assert_eq!(
        changed["by"].as_str(),
        Some(player_id.as_str()),
        "edited by someone else: {changed}"
    );
    assert_eq!(
        changed["edits"][0]["position"], position,
        "server echoed another position: {changed}"
    );
    assert_eq!(
        changed["edits"][0]["state"], test_state,
        "server echoed another state: {changed}"
    );

    let (edit_revision, after) = live_snapshot(&mut stream, &mut codec, &realm)?;
    assert_eq!(
        edit_revision,
        base_revision + 1,
        "snapshot revision did not follow the edit"
    );

    let states = |cells: &[protocol::cells::Cell]| {
        cells
            .iter()
            .map(|cell| ((cell.x, cell.z, cell.y), cell.state))
            .collect::<HashMap<_, _>>()
    };

    let before = states(&baseline);
    let now = states(&after);
    assert_eq!(
        before.len(),
        baseline.len(),
        "duplicate record keys in baseline"
    );
    assert_eq!(now.len(), after.len(), "duplicate record keys after edit");

    let predicted = (target.x, target.z, target.y);
    let diff: Vec<_> = now
        .iter()
        .filter_map(|(key, state)| match before.get(key) {
            Some(old) if old != state => Some((*key, *old, *state)),
            None => Some((*key, 0, *state)),
            Some(_) => None,
        })
        .collect();

    assert_eq!(
        diff,
        vec![(predicted, target.state, test_state)],
        "the edit did not land on the record predicted by the (x, z, y, state) layout; \
         baseline={before:?} after={now:?}",
    );

    // --- restore the world to its exact baseline ---------------------------
    live_send(
        &mut stream,
        &json!({
            "type": "edit_blocks",
            "realm": realm,
            "edits": [{"position": position, "state": target.state}],
        }),
    )?;

    let restored = live_recv(&mut stream, &mut codec, "blocks_changed")?;
    assert_eq!(
        restored["revision"].as_u64(),
        Some(base_revision + 2),
        "restore did not bump: {restored}"
    );
    assert_eq!(
        restored["edits"][0]["state"], target.state,
        "restore echoed wrong state: {restored}"
    );

    let (final_revision, final_cells) = live_snapshot(&mut stream, &mut codec, &realm)?;
    assert_eq!(final_revision, base_revision + 2, "final revision mismatch");
    assert_eq!(
        sorted(&final_cells),
        sorted(&baseline),
        "world was not restored to the baseline overlay"
    );

    // Close the session the way the official client does, so the next live
    // test does not collide with a lingering session on the same token.
    live_send(&mut stream, &json!({"type": "leaving", "why": "title"}))?;
    std::thread::sleep(Duration::from_millis(200));

    println!(
        "cells layout verified live: {} records, edit round-trip at {position} restored cleanly",
        baseline.len(),
    );

    Ok(())
}

/// Regression test: `hello.name` must match the token's account.
///
/// A valid-format but mismatched name is rejected as
/// `reconnect credentials were not accepted` (verified solo against the live
/// server after a gap, with the matching-name control passing). If this test
/// ever sees a `welcome`, the server started ignoring `name` and the docs
/// (`README.md`, `PROTOCOL.md`) need updating.
#[test]
#[ignore = "Requires an internet connection and the official Pebble server"]
fn hello_name_must_match_reconnect_account() -> anyhow::Result<()> {
    let mut stream = live_connect()?;
    let mut codec = PacketCodec::new();

    live_send(
        &mut stream,
        &json!({
            "type": "hello",
            "version": 4,
            "name": "pebble_probe_123",
            "invite": null,
            "reconnect": live_token(),
            "build": LIVE_BUILD,
        }),
    )?;

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut buffer = [0u8; 16 * 1024];
    loop {
        while let Some(packet) = codec
            .decode::<Value>()
            .map_err(|err| anyhow::anyhow!("{err:?}"))?
        {
            match packet["type"].as_str() {
                Some("welcome") => anyhow::bail!(
                    "server accepted a mismatched name ({:?}); `name` is now \
                     ignored - update README.md and PROTOCOL.md",
                    packet["player"]["name"]
                ),
                Some("error") => {
                    println!("mismatched name rejected as expected: {packet}");
                    return Ok(());
                }
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            anyhow::bail!("no welcome/error within 15s (network problem, not name validation)");
        }
        match stream.read(&mut buffer) {
            Ok(0) => anyhow::bail!("server closed the connection without answering"),
            Ok(read) => codec.feed(&buffer[..read]),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
}
