# AGENTS.md

Instructions for AI agents working in this repository.

## What this is

A Bevy 0.20 voxel client for the online game **Pebble**, plus a
reverse-engineered, capture-verified description of Pebble's wire protocol.
The rendering side (`src/main.rs`, `src/terrain.rs`, `src/blocks.rs`) runs
fully offline against a local terrain approximation; the protocol side
(`src/protocol/`) is verified against the official server.

## Ground-truth policy

**Captured packets in `logs/` (build 2026121207) are ground truth.** When a
source disagrees with the captures, the captures win:

1. `logs/*.log` — live captures of build `2026121207` (via `tools/proxy.py`).
2. `PROTOCOL.md` — verified protocol reference derived from those captures
   and round-trip tested against the live server. Update it when analysis
   changes.
3. `pebble-re/` — **read-only submodule**, community RE notes written against
   builds `2026121203/04`. Useful background, but partly outdated (e.g. its
   `cells` varint theory is refuted — see `PROTOCOL.md`). Never edit it, and
   never treat a claim there as verified without checking a capture.

If a capture cannot answer a question, say the claim is unverified rather
than borrowing an unconfirmed statement from `pebble-re`.

## Commands

```bash
cargo build                 # dev build (fast-ish; bevy deps are opt-level 3)
cargo test                  # offline unit tests (protocol codecs, terrain, blocks)
cargo run --release         # run the game client offline
cargo run --release -- --online   # join the official server (needs ./reconnect_token)

# Live protocol tests (cells layout, name rule, full online session) —
# require internet; the cells test mutates then restores the real account
# world. They share one token: run ONE filter at a time, never in parallel:
cargo test -- --ignored --nocapture cells
```

The environment is a nix flake (`.envrc` → `use flake`); enter it with
`direnv allow` if `python3` / system libs are missing.

Python tooling is dependency-free (stdlib only):

```bash
python3 tools/parse_log.py logs/join.log --summary   # frame inventory of a capture
python3 tools.dump_frames.py logs/join.log          # one line per frame: C->S/S->C + json
python3 tools/schema_report.py logs/*.log            # per-type field schemas
python3 tools/gen_voxel_texture.py                   # regenerate assets/voxel_texture.png
```

## Capturing traffic

`tools/proxy.py` is a TLS MITM proxy: point the game client at
`127.0.0.1:28443` (no `tls://` scheme → plaintext to the proxy) while it
forwards to `pebbleworlds.com:28443`, and it appends hex-dumped frames to
`packets.log`. Feed those dumps to `tools/parse_log.py`. New captures go in
`logs/` and should be named after the session (`join.log`, `leave.log`, …).

## Login tokens

`hello` **requires exactly one credential** — the server rejects
`invite: null, reconnect: null` with
`{"type":"error","message":"send one invite or reconnect credential"}`.
Token sources, most convenient first:

1. The `reconnect_token` file at the repo root (gitignored, read by the live
   test via `include_str!`; account `qwen`). Never commit or print it.
2. `welcome.reconnect` from a fresh capture (the server may rotate the token
   per session — if the live test fails with an auth error, refresh that file
   from the newest welcome).
3. `token` in the real client's `account-<digest>.json` config file.
4. A website `invite` (`pb_` + 64 hex) from the device-code flow documented
   in `pebble-re/docs/LOGIN.md`.

The committed captures in `logs/` are redacted: their `reconnect` values were
replaced in place with a same-length `REDACTED…` placeholder, so the frames
still parse byte-for-byte but contain no usable credential. **Fresh captures
contain live tokens** — redact them the same way (or don't commit them) before
adding a new capture to the repo.

Token mechanics worth knowing:

- `network::load_token()` trims whitespace — the token file has a trailing
  newline. Anything reading the file with `include_str!` must trim too (an
  untrimmed newline makes the server answer
  `reconnect credentials were not accepted`).
- When `welcome.reconnect` differs from what was sent, `main()` writes the new
  token back to `reconnect_token`.
- `hello.name` must match the account the token belongs to (mismatch →
  `reconnect credentials were not accepted`); `--name` defaults to `qwen`.
- The server rejects a second concurrent session on the same token, so the
  `#[ignore]`d live tests must not run in parallel
  (`cargo test -- --ignored --nocapture <filter>` one at a time).

## Layout

- `src/protocol/codec.rs` — length-prefixed JSON framing (4-byte BE length,
  16384-byte cap). Solid, tested.
- `src/network.rs` — online session: synchronous handshake (`hello` →
  `welcome`, then `join`), then a worker thread owning the socket. Bevy talks
  to it through `Net(Option<NetHandle>)` (command/event channels);
  `net_sync` applies events, `net_pose` reports movement at ~10 Hz. Packet
  translation is pure and unit-tested; renderer-free on purpose. Also owns
  the wire↔local coordinate conversion (`RealmBounds`, sized by
  `--world-size`; bounds are per-realm and per-account, no packet carries
  them).
- `src/protocol/cells.rs` — `block_snapshot_cells` payload codec: base64 of
  fixed 7-byte LE records `{x:u16, z:u16, y:u8, state:u16}`. **Verified live**;
  JSON positions are `[x, y, z]` while records store `(x, z, y)`.
- `src/protocol/messages.rs` — serde message structs. **Stale**: only
  Hello/Welcome/Joined/Pong/Ping are modeled; the capture contains 76 types
  (inventory in `PROTOCOL.md`). Prefer parsing as `serde_json::Value` (as the
  live test does) until this file is refreshed.
- `src/blocks.rs` — `from_pebble_state` / `to_pebble_state`: wire `state =
  (index << 6) | (sub << 4) | var` bridge to the local palette; the ids are
  capture-verified (see PROTOCOL.md "Block ids").
- `src/main.rs` — Bevy app plus the live-test helpers (`live_connect`,
  `live_send`, `live_recv`, `live_snapshot`) and
  `verifies_cells_layout_against_live_server`.
- `PROTOCOL.md` — the protocol reference; keep it in sync with new findings.

## Gotchas

- The block material table (`blocks::from_pebble_state` /
  `to_pebble_state`) is **capture-verified for 17 ids** (official client
  placed known blocks through `tools/proxy.py`, 2026-12-14; see PROTOCOL.md
  "Block ids"). Everything else still bridges to stone: bedrock (placement not
  captured), terrain-only ids never seen on the wire (water, ores, gravel,
  leaves, lava), the nonexistent diamond ore/tall grass, and unnamed
  snapshot indices (39, 51, 52, 61, 237). Wooden Door halves decode as
  planks because the local palette has no door. Re-verify with a fresh
  `tools/proxy.py` capture before trusting any new id.
- The live test **modifies a real account's home world** (edits one block,
  asserts only the predicted record changed, restores, asserts baseline
  equality). It needs internet and the token above; it is `#[ignore]`d so
  `cargo test` never runs it by accident.
- Bevy first build is slow; subsequent builds are incremental.
- Known dead-code warnings in `CodecError` are pre-existing and harmless.
- Uncommitted work is normal here; check `git status` before assuming a file
  is tracked (`logs/`, `PROTOCOL.md`, `cells.rs` may be new).
