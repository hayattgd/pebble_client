# AGENTS.md

Instructions for AI agents working in this repository.

## What this is

A Bevy 0.20 voxel client for the online game **Pebble**, plus a
reverse-engineered, capture-verified description of Pebble's wire protocol.
The rendering side (`src/main.rs`, `src/terrain.rs`, `src/blocks/`) runs
fully offline against a local terrain approximation; the protocol side
(`src/protocol/`) is verified against the official server.

## Ground-truth policy

**Captured packets in `logs/` (build 2026121207) are ground truth.** When a
source disagrees with the captures, the captures win:

1. `logs/*.log` — live captures of build `2026121207` (via `tools/proxy.py`).
2. `PROTOCOL.md` — verified protocol reference derived from those captures
   and round-trip tested against the live server. Update it when analysis
   changes.
3. `pebble-re/` — **read-only submodule**, community RE notes written mostly against
   build `2026121207`. Useful background, but partly outdated (e.g. its
   `cells` varint theory is refuted — see `PROTOCOL.md`). Never edit it, and
   never treat a claim there as verified without checking a capture.
   Exception: `pebble-re/docs/ITEMS.md` is current and reliable (item/stack
   schema, separate block/item registries) — cite it for anything item-shaped.

If a capture cannot answer a question, say the claim is unverified rather
than borrowing an unconfirmed statement from `pebble-re`.

## Commands

```bash
cargo build                 # dev build (fast-ish; bevy deps are opt-level 3)
cargo test                  # offline unit tests (protocol codecs, terrain, blocks)
cargo run --release         # run the game client offline
cargo run --release -- --online   # join the official server (needs ./reconnect_token)
cargo run --release -- --online --hall   # same, but sit in the hall where chat is
cargo run --release -- --online --hall --world hall  # + local save overlay

# Live protocol tests (cells layout, name rule, full online session, hall
# join) — require internet; the cells test mutates then restores the real
# account world. They share one token: run ONE filter at a time, never in
# parallel:
cargo test -- --ignored --nocapture cells
```

The environment is a nix flake (`.envrc` → `use flake`); enter it with
`direnv allow` if `python3` / system libs are missing.

Python tooling is dependency-free (stdlib only):

```bash
python3 tools/parse_log.py logs/join.log --summary   # frame inventory of a capture
python3 tools/schema_report.py logs/*.log            # per-type field schemas
python3 tools/gen_voxel_texture.py                   # regenerate voxel_texture.png + block_icons.png
python3 tools/terrain_text.py selftest               # round-trip the terrain store
python3 tools/terrain_annotator.py                   # browser GUI on 127.0.0.1:8765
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

- `src/main.rs` — entry point: module declarations and `app::run()`.
- `src/app.rs` — Bevy app assembly (plugins, resources, systems, observers),
  startup `setup`, cursor grab/release helpers and `fold_seed`.
- `src/cli.rs` — argument parsing (`Args`, `parse_args`) and `--help` text.
- `src/player.rs` — `Player`/`ClientState`, movement, block interaction,
  hotbar input, target outline and palette cycling.
- `src/world.rs` — `MainWorld` voxel config, `WorldSeed`, local save config,
  pending world load/autosave systems and `apply_wire_state`.
- `src/chat/` — chat log and `chat_history.log` persistence
  (`mod.rs`), local `;` command parser/executor (`commands.rs`), composer
  input and chat UI (`ui.rs`), tests (`tests.rs`). Local commands use a `;`
  prefix so `/` and plain text go to the server verbatim. Chat keeps a bounded
  in-memory log, preloads/appends rendered lines, and supports wheel/PgUp/PgDn
  scrollback and Up/Down recall of sent lines.
- `src/session.rs` — online-mode session state (`Net`, `NetStatus`),
  `net_sync`/`net_pose`, and remote players drawn as coloured capsule markers
  (`RemotePlayers` ← `NetEvent::Poses` → one `RemotePlayerMarker` entity
  each, expired after `REMOTE_PLAYER_TIMEOUT`). Their position is the server's
  feet position, so the local terrain approximation can leave them
  floating/sunk.
- `src/ui/` — HUD markers and `update_ui` (`hud.rs`); inventory overlay split
  into shared state/helpers (`inventory/mod.rs`), creative block tab
  (`inventory/creative.rs`, icon hotbar, click-to-assign, drag/drop swap),
  read-only profile tab (`inventory/profile.rs`), drag/pointer observers
  (`inventory/drag.rs`, cursor ghost), overlay input/rebuild (`inventory/overlay.rs`)
  and tests (`inventory/tests.rs`).
- `src/network/` — online session split into `mod.rs` (constants, public API,
  synchronous `hello` → `welcome` handshake, `connect`, `NetCommand`),
  `bounds.rs` (`RealmBounds` wire↔local conversion, sized by `--world-size`;
  bounds are per-realm and per-account, no packet carries them),
  `wire.rs` (packet builders, `ProgressBuffer` page assembly → gunzip →
  `NetEvent::Inventory`, `translate`), `worker.rs` (TLS stream + worker thread
  owning the socket) and `tests.rs`. Packet translation is pure and
  renderer-free; chat transport (`chat_packet` → `channel_chat`,
  `styled_chat` / plain `chat` → `NetEvent::Chat`, no local echo) and presence
  (`poses` / `poses_moving` → `NetEvent::Poses`; empty lists are dropped) live
  in `wire.rs`.
- `src/world_save.rs` — local world overlay save/load (`saves/<name>.json`).
  Records only cells the player placed or broke, stores wire states, and
  `apply_world` clears the `VoxelWorld` edits before reapplying. Used for
  rebuilt hall terrain (the hall sends no terrain/snapshot): `--world NAME`
  loads at startup and autosaves on exit; `;save [NAME]` / `;load [NAME]`
  work from chat. `saves/` is gitignored.
- `src/inventory.rs` — read-only `inventory` parser (`SavedStack` shape from
  `pebble-re/docs/ITEMS.md` §1). Item ids are **item**-registry ids, not block
  states, and have no offline name table, so the UI shows raw ids. The panel
  is a clickable/hoverable grid plus an item-hotbar strip; it only inspects
  local data and never uploads `save_progress`.
- `src/protocol/codec.rs` — length-prefixed JSON framing (4-byte BE length,
  16384-byte cap). Solid, tested.
- `src/protocol/cells.rs` — `block_snapshot_cells` payload codec: base64 of
  fixed 7-byte LE records `{x:u16, z:u16, y:u8, state:u16}`. **Verified live**;
  JSON positions are `[x, y, z]` while records store `(x, z, y)`.
- `src/protocol/messages.rs` — serde message structs. **Stale**: only
  Hello/Welcome/Joined/Pong/Ping are modeled; the capture contains 88 types,
  89 including the plain `chat` form seen live (chat and inventory in
  `PROTOCOL.md`). Prefer parsing as `serde_json::Value` (as the live test does)
  until this file is refreshed.
- `src/blocks/` — split into `mod.rs` (constants, `RenderKind`, `BlockDef`,
  palette helpers), `table.rs` (the 58-entry `BLOCKS` table + `def_of`),
  `texture.rs` (`TILE_COUNT`, `texture_indices`, `face_color`) and `wire.rs`
  (`from_pebble_state` / `to_pebble_state`: wire `state =
  (index << 6) | (sub << 4) | var` bridge to the local palette; the ids are
  capture-verified, see PROTOCOL.md "Block ids").
- `src/terrain.rs` — deterministic approximated terrain generator.
- `src/live_test.rs` — `#[cfg(test)]` live-test helpers (`live_connect`,
  `live_send`, `live_recv`, `live_snapshot`) and
  `verifies_cells_layout_against_live_server`.
- `PROTOCOL.md` — the protocol reference; keep it in sync with new findings.
- `TERRAIN_GEN.md` — world-generation notes: client-side generation from
  `(seed, terrain)`, the sparse edit overlay, the 16-field generator record
  [RE], and the path to a 100% shape match.
- `terrain_data/` — human-readable terrain observations (the only reliable
  source is reading the official client). `worlds/<name>/` holds `world.toml`
  + `columns.csv` (x,z,height,surface_state) + `cells.csv` (x,y,z,state) +
  `shots/`; all text is hand-editable and merge-friendly. `tools/terrain_text.py`
  validates/compiles/scores; `tools/terrain_annotator.py` is the localhost
  browser GUI for transcribing screenshots. `compiled/` and `experiments/`
  are derived and gitignored; `logs/` stays untrusted input.

## Gotchas

- The block material table (`blocks::from_pebble_state` /
  `to_pebble_state`) is **capture-verified for 17 placements** (official
  client placed known blocks through `tools/proxy.py`, 2026-12-14; see
  PROTOCOL.md "Block ids"). The wider palette (58 blocks, ids 1–57) maps
  natural/building/wild ids from `pebble-re/docs/BLOCKS.md` — a 1207
  reconstruction, **not capture-verified** — including variant data nibbles
  (6/7 data 1–3 planks/logs, 48 data 7 moss block, 58 data 7 ash block,
  85 data 16–22 snow block). Door halves now decode to `DOOR`, not planks.
  Diamond Ore has no Pebble id and falls back to stone; unmatched snapshot
  indices (39, 51, 52, 237) also decode as stone. Re-verify doc-derived ids
  with a fresh `tools/proxy.py` capture before trusting them.
- The live test **modifies a real account's home world** (edits one block,
  asserts only the predicted record changed, restores, asserts baseline
  equality). It needs internet and the token above; it is `#[ignore]`d so
  `cargo test` never runs it by accident.
- Bevy first build is slow; subsequent builds are incremental.
- **Chat is delivered realm-first, and a home session hears almost nothing.**
  Live probes (2026-12-15): a hall session received 7/7 messages from a hall
  player; a home session received 0 across ~25 min while the same player
  chatted from the hall. The capture shows a home session receiving a
  home-realm sender, and the hall capture shows home-realm senders reaching a
  hall session. Receiving is not broken — it is server-side routing, and every
  client-controlled trigger (`client_info`, `publish_head_look`,
  `get_player_heads`, `outfit`, `look`, `watch_realms`, a 62-frame replay of
  the official C→S sequence) was ruled out. Use `--hall` to watch public chat;
  see PROTOCOL.md "Delivery scope".
- A hall `joined` has **no `terrain`** and `seed: null`; requiring `terrain`
  silently drops the frame (the hall session then looks dead). The hall also
  sends no snapshot, so its real layout cannot be downloaded; use
  `--world hall` to persist a locally rebuilt overlay (`saves/hall.json`).
  `;quit` and window close autosave, but Ctrl+C does not — run `;save` first.
- Known dead-code warnings in `CodecError` are pre-existing and harmless.
- Uncommitted work is normal here; check `git status` before assuming a file
  is tracked (`logs/`, `PROTOCOL.md`, `cells.rs` may be new).
