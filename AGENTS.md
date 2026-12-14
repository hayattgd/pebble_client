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
cargo run --release         # run the game client

# Live protocol test — requires internet, mutates then restores the real
# account world (edit one block, verify, restore, re-verify):
cargo test -- --ignored --nocapture cells
```

The environment is a nix flake (`.envrc` → `use flake`); enter it with
`direnv allow` if `python3` / system libs are missing.

Python tooling is dependency-free (stdlib only):

```bash
python3 tools/parse_log.py logs/join.log --summary   # frame inventory of a capture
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

## Layout

- `src/protocol/codec.rs` — length-prefixed JSON framing (4-byte BE length,
  16384-byte cap). Solid, tested.
- `src/protocol/cells.rs` — `block_snapshot_cells` payload codec: base64 of
  fixed 7-byte LE records `{x:u16, z:u16, y:u8, state:u16}`. **Verified live**;
  JSON positions are `[x, y, z]` while records store `(x, z, y)`.
- `src/protocol/messages.rs` — serde message structs. **Stale**: only
  Hello/Welcome/Joined/Pong/Ping are modeled; the capture contains 76 types
  (inventory in `PROTOCOL.md`). Prefer parsing as `serde_json::Value` (as the
  live test does) until this file is refreshed.
- `src/blocks.rs` — `from_pebble_state`: `state = material << 4 | variant`
  bridge to the local palette.
- `src/main.rs` — Bevy app plus the live-test helpers (`live_connect`,
  `live_send`, `live_recv`, `live_snapshot`) and
  `verifies_cells_layout_against_live_server`.
- `PROTOCOL.md` — the protocol reference; keep it in sync with new findings.

## Gotchas

- The live test **modifies a real account's home world** (edits one block,
  asserts only the predicted record changed, restores, asserts baseline
  equality). It needs internet and the token above; it is `#[ignore]`d so
  `cargo test` never runs it by accident.
- Bevy first build is slow; subsequent builds are incremental.
- Known dead-code warnings in `CodecError` are pre-existing and harmless.
- Uncommitted work is normal here; check `git status` before assuming a file
  is tracked (`logs/`, `PROTOCOL.md`, `cells.rs` may be new).
