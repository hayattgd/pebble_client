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
source disagrees with the captures, the captures win. The live server now
requires build `2026121602` (`update_required`), so `network::BUILD` and
`LIVE_BUILD` send `2026121602`. Live `2026121602` captures exist in
`logs/2026121602_packets.log` / `.json.log`; handshake/world/snapshot/edit/
progress shapes are unchanged from 1207, while 1602 block IDs remain unknown
and the profile's `inventory.main` grew to 45 slots plus `door_keys`:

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
cargo run --release -- --survival  # start in client-local survival mode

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
forwards to `pebbleworlds.com:28443`, and it writes hex-dumped frames to
stdout by default (`--output FILE` redirects, e.g. `-o packets.log`;
`--json` emits JSON lines instead). Feed those dumps to
`tools/parse_log.py`. New captures go in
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
  hotbar input, pose toggles (Z/X/G/K), target outline and palette cycling.
  Survival is client-local: breaking adds a block count, placing consumes one
  (`out of <name>` when empty), death freezes movement, and `R` as well as
  `;kill`/`;spawn` respawn.
- `src/survival.rs` — client-local survival mode (`GameMode::Creative` /
  `Survival`, `Survival` resource, starter kit 16 dirt + 16 stone + 8 planks).
  20 HP, 10 heart segments; fall damage (1 HP per block past 3, skipped while
  flying), lava 4 HP/s, drowning (10 s breath then 2 HP/s), regen after 8 s
  without damage; death at 0 HP; `survival_update` runs right after
  `update_player`. Toggled by `--survival` / `;survival` / `;creative`;
  session-local and never uploaded (Pebble has no health/hunger packets).
  Creative ignores counts and takes no damage; switching modes restores full
  health and clears the death state.
- `src/pose.rs` — `Pose` (`stand`/`sit`/`swim`/`crawl`/`ride`), eye/collision
  height, body scale, speed scale and the 1207 `motion` u64 packer
  (`pack_motion`, `from_motion`, pitch + flags + time code). Swimming has a
  verified wire bit; crawl sets the primary sneak flag and sit/crawl/ride set
  the 3-bit `pose_stage` (1/2/3) as a documented client extension. `net_pose`
  sends on the first frame after a pose toggle. Remote `motions` decode back to
  a pose and scale the capsule marker.
- `src/world.rs` — `MainWorld` voxel config, `WorldSeed`, local save config,
  pending world load/autosave systems and `apply_wire_state`.
- `src/lua.rs` — Lua modding via `mlua` (`lua54`, vendored). Loads every
  `mods/*.lua` (`$PEBBLE_MODS` overrides the directory) at startup, one Lua
  state per file with the bootstrap `pebble` API: `pebble.command(name, fn)`
  adds a local `;command` (builtins win; `;help` lists mod commands),
  `pebble.chat` queues client-side-only chat lines (never sent), `pebble.log`
  prints, `pebble.popup(spec, callback)` opens a modal popup (see
  `src/ui/popup.rs`: title, description, `elements` array of text/toggle/yesno
  controls, and buttons; callback gets `result.button` + `result.values`), and
  the optional global `update(dt)` runs every frame from `popup_system`
  (repeated identical update errors are rate-limited). World API (shared
  `LuaWorld`, a main-thread `Rc<RefCell<_>>`): `pebble.get_position()` /
  `pebble.set_position(x, y, z)` read/teleport the local player,
  `pebble.set_block(x, y, z, block)` queues an `edit_blocks` packet (block is
  a palette id, a block name, or `"air"`), and `pebble.send_packet(json)` sends
  a raw JSON packet (new `NetCommand::Raw`); the latter two need `--online`
  and `set_block` needs an editable realm. `lua_world_sync` copies
  `Player.position`/`Net`/`NetStatus` into `LuaWorld` each frame and applies
  queued requests. Stored as a `NonSend` resource because `mlua::Lua` is not
  `Send`.
- `src/ui/popup.rs` — modal popup UI/queue (`PopupUi` resource, observers for
  text focus/toggle/yesno/buttons, keyboard input, cursor handling). Blocks
  gameplay/chat/inventory input while open; Esc resolves `button = "cancel"`,
  Enter presses the first button. Owned by `popup_system` which also ticks
  `LuaMods` and moves popup requests/results between UI and Lua callbacks.
- `mods/` — Lua mods (`mods/example.lua` documents the API and adds `;hello`,
  `;uptime`, `;ask`, `;where`, `;move`, `;block`, `;packet`).
- `src/chat/` — chat log and `chat_history.log` persistence
  (`mod.rs`), local command parser/executor (`commands.rs`), composer
  input and chat UI (`ui.rs`), tests (`tests.rs`). **Only `;` is a local
  command prefix; plain text and every `/command` are forwarded as
  `channel_chat`**. Local commands include `;help`, `;commands`, `;list`, `;realm [name]`,
  `;seed`, `;pos`, `;fly`, `;kill`, `;spawnpoint`,
  `;tp <x> <y> <z> [yaw pitch]`, `;dim home|hall`, `;clearchat`, `;say`,
  `;inv`, `;save`/`;load`, `;quit`, `;survival`/`;creative`,
  `;pose [stand|sit|swim|crawl|ride]` plus `;sit`/`;swim`/`;crawl`/`;ride`/`;stand`.
  `;realm NAME` resolves a title or
  key from the server realm directory and sends `join` (the worker requests
  `list_realms` after `welcome`; `realms`/`dimension_directory`/
  `dimension_entries` feed `RealmDirectory`). Known official commands typed
  with `;` that this client cannot do (`;give`, `;gamemode`, `;time`, `;msg`, …)
  print a local "not available" line. Chat keeps a bounded in-memory log, preloads/appends
  rendered lines, and supports wheel/PgUp/PgDn scrollback and Up/Down recall of
  sent lines. `ChatLine` carries `ChatChannel` (`world`/`global`/`friends`/
  `system`) and an optional sender-realm tag.
- `src/session.rs` — online-mode session state (`Net`, `NetStatus`, including
  the joined `realm.kind`), `net_sync`/`net_pose` (packs `pose::pack_motion`),
  and remote players drawn as coloured capsule markers (`RemotePlayers` ←
  `NetEvent::Poses` → one `RemotePlayerMarker` entity each, expired after
  `REMOTE_PLAYER_TIMEOUT`). Chat builds a `ChatChannel` from `global`/`friends`
  and tags the sender realm only when it differs from ours; `NetEvent::Notice`
  becomes a system line. Their position is the server's feet position, so the
  local terrain approximation can leave them floating/sunk.
- `src/ui/` — HUD markers and `update_ui` (`hud.rs`: 10 health segments hidden
  in creative, hotbar-count text, `Name ×count` selected label, death screen,
  mode/health debug line); inventory overlay split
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
  renderer-free; chat transport (`chat_packet` → `channel_chat`; `styled_chat`,
  plain `chat`, `supporter_chat` and server → client `channel_chat` →
  `NetEvent::Chat`, with a sender-less `from` or `join_leave` / `death_notice`
  → `NetEvent::Notice`; no local echo) and presence (`poses` / `poses_moving`
  → `NetEvent::Poses`; empty lists are dropped) live in `wire.rs`.
  `pose_packet` carries the packed `motion` u64.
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
  local data and never uploads `save_progress`. An empty `progress` sentinel
  (`total: 0`) becomes `NetEvent::InventoryEmpty` and the profile tab shows an
  explicit new-account/empty-progress message instead of waiting forever.
- `src/protocol/codec.rs` — length-prefixed JSON framing (4-byte BE length,
  16384-byte cap). Solid, tested.
- `src/protocol/cells.rs` — `block_snapshot_cells` payload codec: base64 of
  fixed 7-byte LE records `{x:u16, z:u16, y:u8, state:u16}`, plus 9-byte
  extended records when `y` bit 7 (`0x80`) is set: clear the bit for `y` and
  read a 2-byte LE extension after `state` (Hall/dimension snapshots; observed
  `0xffde`/`0xffdf`). **Verified live** for the 7-byte layout; the extended
  form comes from the updated `pebble-re` docs/test client. JSON positions are
  `[x, y, z]` while records store `(x, z, y)`.
- `src/protocol/messages.rs` — typed serde catalogue of every packet this
  client actually sends or handles (`ClientPacket` / `ServerPacket`: hello,
  join, list_realms, leaving, ping, get_progress, get_block_snapshot,
  edit_blocks, pose_motion, channel_chat; welcome, joined, roster, realms,
  dimension_directory/entries, block_snapshot_cells, blocks_changed, chat/
  styled_chat/supporter_chat/channel_chat, join_leave, death_notice, poses/
  poses_moving, name_styles, progress, pong, error, update_required). The
  runtime transport still parses/builds `serde_json::Value` in
  `network/wire.rs` / `worker.rs` so extra or unusual fields never break
  decoding; `PROTOCOL.md` has the full capture inventory.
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
- **There is no command packet; `/commands` is sent as `channel_chat`.**
  Only `;` runs locally. Plain text and every `/command` are forwarded as
  `{"type":"channel_chat","text":"…","global":true,"look":N}` — slash commands
  are not intercepted.

  Capture note (2026-12-16 `packets.log`, official client with heavy `/realm`
  use): the capture contains no command packet and no C→S `channel_chat` with
  `/` text; the official client intercepts `/realm` and emits `join`,
  `lookup_dimensions`, `watch_realms`, `peek_realm` and `about_dimension`.
  New C→S types seen: `about_dimension`, `leaderboard`, `portal_closed`.
- **Chat receive handles several shapes**, not just one: `styled_chat`, plain
  `chat`, `supporter_chat`, server → client `channel_chat`, plus sender-less
  `styled_chat`/`join_leave`/`death_notice` (rendered as notices). A missing
  `from.name` means a notice, not a malformed chat frame. `global`/`friends`
  select the `[global]`/`[friends]` prefix, and a sender realm that differs
  from ours is tagged.
- Poses: only swimming has a captured wire bit (`MOTION2_SWIMMING`); the 1207
  `motion` u64 has no official sit/crawl/ride bit. This client still makes
  every pose visible on the wire: crawl sets the primary sneak flag and
  sit/crawl/ride set `pose_stage` bits 45..47 (1/2/3). That stage mapping is a
  client convention (the official field is item-use stage), relayed verbatim by
  the server; do not present it as capture-verified pose semantics.
- A hall `joined` has **no `terrain`** and `seed: null`; requiring `terrain`
  silently drops the frame (the hall session then looks dead). The hall also
  sends no snapshot, so its real layout cannot be downloaded; use
  `--world hall` to persist a locally rebuilt overlay (`saves/hall.json`).
  `;quit` and window close autosave, but Ctrl+C does not — run `;save` first.
- **Survival mode is client-local only.** Pebble's protocol has no
  health/hunger packets; the official client's survival/creative switch is a
  local game-mode injection. Health, death state and block counts live in the
  `Survival` resource for the session only (never persisted, no
  `save_progress` upload), toggled with `--survival` / `;survival` /
  `;creative`. Fall damage is skipped while flying; fly is still allowed in
  survival by design.
- Known dead-code warnings in `CodecError` are pre-existing and harmless.
- Uncommitted work is normal here; check `git status` before assuming a file
  is tracked (`logs/`, `PROTOCOL.md`, `cells.rs` may be new).
