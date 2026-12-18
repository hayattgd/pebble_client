# Pebble wire protocol — verified against build 2026121207

This document is derived from **live captures of build 2026121207**
(`logs/join.log`, `logs/leave.log`) and was **round-trip verified against the
official server** by `verifies_cells_layout_against_live_server` in `src/live_test.rs`.

> **Current server build (2026-12-18): `2026121602`.** A `hello` carrying
> `build: 2026121207` is now answered with
> `{"type":"update_required","build":2026121602}`, so the client sends
> `2026121602` (`network::BUILD` / `LIVE_BUILD`). Live `2026121602` captures
> are in `logs/2026121602_packets.log` and `.json.log`; the handshake, world,
> snapshot, edit, chat, pose and progress wire shapes are structurally
> unchanged from `2026121207`. The 1602 profile/inventory size differences are
> noted below; 1602 block IDs are still unknown (see
> `pebble-re/docs/BLOCKS.md`, "Current build 2026121602").

The community notes in `pebble-re/` were written against builds `2026121203/04`
and are partly outdated — see [Divergences](#divergences-from-pebble-re-docs).
Where the two disagree, the captures win. Regenerate the evidence with:

```bash
python3 tools/parse_log.py logs/join.log            # frame inventory
python3 tools/schema_report.py logs/*.log           # per-type field schemas
cargo test                                           # offline protocol tests
cargo test -- --ignored --nocapture cells            # live round-trip (see AGENTS.md)
```

## Table of contents

- [Transport and framing](#transport-and-framing)
- [Handshake and session lifecycle](#handshake-and-session-lifecycle)
- [World synchronisation](#world-synchronisation)
- [Block ids](#block-ids)
- [Coordinate space](#coordinate-space)
- [Profile synchronisation (`progress` / `save_progress`)](#profile-synchronisation-progress--save_progress)
- [Chat](#chat)
- [Inventory (inside the profile)](#inventory-inside-the-profile)
- [Movement, presence, keepalive](#movement-presence-keepalive)
- [Message inventory (89 types observed)](#message-inventory-89-types-observed)
- [Notable small messages](#notable-small-messages)
- [Divergences from `pebble-re` docs](#divergences-from-pebble-re-docs)
- [Open questions](#open-questions)

## Transport and framing

- TCP, TLS on `pebbleworlds.com:28443` (plain TCP when the address has no
  `tls://` scheme, which is how `tools/proxy.py` impersonates the server).
- Frame = **4-byte big-endian length** + that many bytes of UTF-8 JSON.
  Cap `0x4000` (16384) bytes; largest observed frame is 11132 B.
- JSON is a serde **internally tagged enum**, tag field `type`.
- Implemented in `src/protocol/codec.rs` (`PacketCodec`).

## Handshake and session lifecycle

### 1. `hello` — exactly one credential is required

```json
{
  "type": "hello",
  "version": 4,
  "name": "qwen",
  "invite": null,
  "reconnect": "<64-hex token>",
  "build": 2026121602
}
```

The server rejects a tokenless handshake (verified live, build 2026121207):

```json
{ "type": "error", "message": "send one invite or reconnect credential" }
```

- `invite` — website-issued, `pb_` + 64 hex. Obtained through the device-code
  flow (`/api/device/start` → `/activate?code=` → `/api/device/poll` →
  `/api/game-login`), see `pebble-re/docs/LOGIN.md`.
- `reconnect` — server-issued 64-hex session token returned by `welcome` and
  persisted by the real client in `account-<digest>.json`. Sources, in order of
  convenience: the gitignored `reconnect_token` file at the repo root (used by
  the live test), `welcome.reconnect` from a fresh `tools/proxy.py` capture, or
  the account file. The committed captures in `logs/` have the token redacted
  to a same-length `REDACTED…` placeholder so frame offsets stay valid.
- `name` is validated together with the token: a valid-format name that does
  not match the token's account is rejected with
  `{"type":"error","message":"reconnect credentials were not accepted"}`
  (verified live with a solo control run; `welcome.player.name` always echoes
  the account). Names must be 3–24 letters, numbers or underscores.
- Only one session per token: a second `hello` on the same token while
  another connection is active gets the same
  `reconnect credentials were not accepted` error.
- Token rotation: the community captures show `welcome` issuing a _fresh_ token
  per session; our capture and both live runs returned the _same_ token. Always
  use the newest one and treat rotation as expected.

### 2. `welcome`

```json
{
  "type": "welcome",
  "version": 4,
  "player": {
    "id": "eed1cd…beb1",
    "name": "qwen",
    "realm": { "kind": "hall" }
  },
  "reconnect": "<64-hex token>",
  "home_seed": 10320515551699904068,
  "home_terrain": 9,
  "mirror": false
}
```

followed by `friends`, `roster`, `poses`.

### 3. lobby requests, then `join` → `joined`

Client sends `list_realms`, `get_progress`, `get_paintings`; server answers
`realms` (`{"dimensions":["book-…"]}`), `dimension_directory`, `progress`
pages, `friends_page`, `name_styles`, `wearing`, `operator`, `dimension_added`,
`shared_book`, `painting_shared` ×12, `recent_paintings`, then
`lookup_dimensions {request, names}` → `dimension_entries {request, dimensions}`.

```json
{"type":"join","realm":{"kind":"home","owner":"eed1cd…beb1"}}
{"type":"joined","realm":{"kind":"home","owner":"eed1cd…beb1"},
 "seed":10320515551699904068,"terrain":9,"revision":29,"editable":true}
```

Verified invariants: `joined.seed == welcome.home_seed`,
`joined.terrain == welcome.home_terrain`, `joined.realm == join.realm`.
After `joined` the server pushes `clock`, `mob_roles`, `dungeon`,
`auction_board`, `shop_state`.

### 4. Leaving

```json
{"type":"leaving","why":"title"}   // then save_progress ×11, then:
{"type":"progress_saved"}
```

## World synchronisation

### Snapshot

```json
{"type":"get_block_snapshot","realm":{…}}
{"type":"block_snapshot_cells","realm":{…},"revision":29,
 "cells":"MQCsAEGCDDEA…","complete":true}
```

**`cells` = standard base64 of a packed record stream** — no header, no
compression, 7 bytes per ordinary edited cell, little-endian:

| offset | size | field   | type              |
| -----: | ---: | ------- | ----------------- |
|      0 |    2 | `x`     | u16 LE            |
|      2 |    2 | `z`     | u16 LE            |
|      4 |    1 | `y`     | u8 (grows upward; bit 7 = extended) |
|      5 |    2 | `state` | u16 LE            |

Extended records (official Hall/dimension snapshots, documented in the updated
`pebble-re/PROTOCOL.md` and implemented by `pebble-re/client/protocol.py`) set
bit 7 of the `y` byte, clear it to recover `y`, and append a 2-byte LE
extension after `state` (observed `0xffde` / `0xffdf`), making the record 9
bytes. Example: `56 00 3f 00 c0 00 18 df ff` = `(x=86, z=63, y=64, state=6144,
extra=0xffdf)`. Both encodings must be accepted; no extended record appears in
`logs/join.log`.

JSON `position` arrays are `[x, y, z]`, so a record stores them as `(x, z, y)`.
The stream is a sparse **edit overlay** — only cells differing from the terrain
generated from `(seed, terrain)` are present (16 records / 112 bytes in the
capture), sorted by `x`, then `z`, then `y`. Codec: `src/protocol/cells.rs`.

Evidence for the layout:

1. The client's own `edit_blocks {"position":[62,67,158]}` in the same capture
   corresponds to the snapshot record `(x=62, z=158, y=67)` — fixes `x` vs `z`
   and `[x,y,z]` ordering (JSON `[x,y,z]` is confirmed independently by
   `pose_motion.position` where the middle value is the height).
2. `y` values are 46–86 (plausible terrain heights); the u16 slots reach 363
   (horizontal extent ≥ 400, consistent with `realm_props`/portal positions).
3. Column pairs differ by exactly 16 in `state`, i.e. the material field
   (`state >> 4`) increments by 1 while index and variant stay fixed — the
   pair is now identified as Wooden Door bottom → top (sub 0 → 1 of index 50,
   see "Block ids"), confirming `state = (index << 6) | (sub << 4) | var`.
4. Live round-trip: editing `[49,65,172]` changed **only** the record decoding
   to `(49,172,65)` and no other — a `(x,y,z)` or `(z,x,y)` layout would have
   moved the change to a different record and failed the assertion.

> The older community docs (`pebble-re/docs/WORLD.md` §5) described `cells` as
> a "6-varint LEB128 stream". That reading only holds while every coordinate
> byte is `< 0x80`; their sample record `(67, 0, 93, 1, 65, 1539)` is exactly the
> fixed layout above (`x=67, z=349, y=65, state=3203`) with the u16 halves read
> as separate "varints". A payload containing a byte ≥ 0x80 (e.g. `ac 00` = z 172)
> breaks the varint parse. Updated `pebble-re` docs now agree on fixed records
> plus the extended `y` bit-7 form.

### Edits

```json
{"type":"edit_blocks","realm":{…},
 "edits":[{"position":[62,67,158],"state":3206}]}
{"type":"blocks_changed","realm":{…},"revision":30,
 "by":"eed1cd…beb1","edits":[{"position":[62,67,158],"state":3206}]}
```

- `revision` is monotonic per realm; every accepted edit bumps it by 1
  (verified live: 31 → 32 → 33).
- `by` is the editing player's id; the server echoes `edits` verbatim.
- `state == 0` means "cell cleared to air" (present in the overlay).
- **How to get ground truth**: run `tools/proxy.py` in front of the official
  client, place known blocks (dirt, grass, stone, planks, a wooden door) in
  the real game, and read their `edit_blocks` states from the capture.

## Block ids

The wire `state` for a cell packs a 10-bit block id and a 6-bit data field:
`state = (block_id << 6) | data`, so `material = state >> 4` is
`4 × block_id + (data >> 4)` (the decode in build 2026121207 is
`data = state & 63`, `block_id = state >> 6`; see
`pebble-re/docs/BLOCKS.md`). The states below are capture-verified: the
official client placed each block through `tools/proxy.py` (2026-12-14) and
the 31 emitted `edit_blocks` states matched the operator's on-screen block
list 1:1. States are for `data 0` unless noted.

| state           | block id | block                              |
| --------------- | -------- | ---------------------------------- |
| `0`             | 0        | air                                |
| `64`            | 1        | stone                              |
| `128`           | 2        | cobblestone                        |
| `192`           | 3        | dirt                               |
| `256`           | 4        | grass                              |
| `320`           | 5        | sand                               |
| `384`           | 6        | Oak Planks                         |
| `448`           | 7        | Oak Log                            |
| `512`           | 8        | glass                              |
| `640`           | 10       | torch (pre-existing `642` = data 2) |
| `3072`          | 48       | Mossy Cobblestone                  |
| `3200` / `3216` | 50       | Wooden Door bottom / top           |
| `3648`          | 57       | SandStone                          |
| `5440`          | 85       | Snow                               |
| `6208`          | 97       | Cactus                             |
| `6720`          | 105      | Stone Bricks                       |
| `13184`         | 206      | Obsidian                           |
| `13604`         | 212      | Flower (data 36)                   |

The rest of the id space used by the local palette is decoded from
`pebble-re/docs/BLOCKS.md` — a bounded reconstruction of build 2026121207,
**not capture-verified**. The ids the client maps:

| block id | token             | block               | notes                          |
| -------- | ----------------- | ------------------- | ------------------------------ |
| 1        | `stone`           | Stone               | captured                       |
| 6        | `planks`          | Oak Planks          | captured; data 1/2/3 Maple / Redwood / Mangrove Planks |
| 7        | `log`             | Oak Log             | captured; data 1/2/3 Maple / Redwood / Mangrove Log |
| 8        | `glass`           | Glass               | captured                       |
| 9        | `bedrock`         | Bedrock             | placement never captured       |
| 10       | `torch`           | Torch               | captured                       |
| 48       | `mossy_cobble`    | Mossy Cobblestone   | captured; data 7 `moss_block`  |
| 50       | `door`            | Wooden Door         | captured                       |
| 53       | `water`           | Water               | all data values select water   |
| 54       | `lava`            | Lava                | all data values select lava    |
| 55       | `hardened_clay`   | Hardened Clay       |                                |
| 56       | `clay`            | Clay                |                                |
| 57       | `sandstone`       | Sandstone           | captured                       |
| 58       | `gravel`          | Gravel              | data 7 `ash_block`             |
| 61       | `mud`             | Mud                 |                                |
| 63       | `iron_ore`        | Iron Ore            |                                |
| 64       | `gold_ore`        | Gold Ore            |                                |
| 65       | `copper_ore`      | Copper Ore          |                                |
| 70       | `coal_ore`        | Coal Ore            |                                |
| 79       | `leaves`          | Oak Leaves          |                                |
| 81       | `short_grass`     | Short Grass         |                                |
| 82       | `maple_leaves`    | Purple Maple Leaves |                                |
| 85       | `snow_layer`      | Snow                | captured; data 16–22 `snow_block` |
| 87       | `pine_leaves`     | Pine Needles        |                                |
| 90       | `redwood_leaves`  | Redwood Leaves      |                                |
| 96       | `wool`            | Wool                |                                |
| 97       | `cactus`          | Cactus              | captured                       |
| 100      | `ice`             | Ice                 |                                |
| 102      | `snow_block`      | Snow Block          |                                |
| 105      | `stone_bricks`    | Stone Bricks        | captured                       |
| 106      | `sandstone_bricks`| Sandstone Bricks    |                                |
| 107      | `polished_stone`  | Polished Stone      |                                |
| 108      | `clay_bricks`     | Clay Bricks         |                                |
| 111–114  | `wool_*`          | Red/Blue/Yellow/Green Wool |                         |
| 119      | `chalkstone`      | Chalkstone          |                                |
| 120      | `cinderstone`     | Cinderstone         |                                |
| 180      | `sulfur`          | Sulfur Block        |                                |
| 181      | `basalt`          | Basalt              |                                |
| 185      | `bone_block`      | Bone Block          |                                |
| 206      | `obsidian`        | Obsidian            | captured                       |
| 212      | `flower_red`      | Red Flower          | captured data 36; data 32–47 select flower variants |

`BLOCKS.md` has **no diamond ore**, so the local Diamond Ore has no wire id
and `to_pebble_state` falls back to stone, keeping the edit visible on both
sides. The data nibble matters only for variant blocks: block 6 data 1–3
(planks), block 7 data 1–3 (logs), block 48 data 7 (Moss Block), block 58
data 7 (Ash Block) and block 85 data 16–22 (Snow Block). Everything else uses
data 0 unless captured otherwise.

Door mechanics: a door is a two-high pair — bottom `3200+data`, top
`3216+data` — sent as both cells in one `edit_blocks` frame. Open/close
toggles bit 2 of `data` (observed `2↔6`, `0↔4`, `5↔1`). The overlay also
holds lone door halves: 185 `3222` cells form an L-line at `y65`,
`z0`/`x82` and render as a paneled wooden wall in the official client
(`logs/swappy-20261214_185724.png`).

The earlier claim that leaves, ores, gravel, water, lava and bedrock had no
ids is retired: `BLOCKS.md` names all of them, though only the 17 placements
above are capture-verified. Creative mode's inability to pick some of them up
is a gameplay restriction, not a missing wire id. Terrain-only ids still
never appear in a capture for a different reason: the wire only carries
edited cells, and no capture contains a full terrain snapshot.

Snapshot indices the client still decodes as stone (they are named in
`BLOCKS.md` but are not in the local palette):

- 39: `wheat_crop`, states `2500–2503`, a 24-cell cluster at `y65`, `z187–199`
- 51: `portal_stand`, state `3264` (placed at `[96,69,47]` in the pebble-re session capture)
- 52: `portal_stand_lit`, state `3328` (placed at `[96,69,47]` in the pebble-re session capture)
- 237: `gravestone`, state `15185` at `[3,83,1]`

Index 61 (state `3904` at `[83,67,242]`) is `mud` in `BLOCKS.md` and now
decodes to the local Mud block.

## Coordinate space

- Wire positions are **never negative**. In the home realm (account `qwen`)
  `x` and `z` wrap modulo 384 (`0..383`) and `y` is capped `0..=128`
  (observed in-game 2026-12-14). The captures corroborate the sign
  convention — all 60 position triples in `logs/*.log` are non-negative
  (`x` 62..86, `y` 64..68, `z` 42..158) — but none crosses a boundary, so
  the wrap itself is not capture-verifiable.
- The limits belong to the realm instance: they differ between dimensions
  **and between accounts** (another account can walk past 383 in its home
  realm). **No packet announces them** — `welcome`, `joined` and
  `dimension_added` carry seed/terrain/generation knobs but no size field
  (field scan of `logs/*.log` found none).
- The client converts at its network boundary
  (`src/network/bounds.rs::RealmBounds`): outbound edits/poses wrap x/z into range
  (a y outside `0..=128` drops the upload rather than misplacing it), and
  inbound cells/edits/poses map past half the range to negative so a cluster
  stays contiguous around the origin. The size comes from `--world-size`
  (default 384 = the observed home value for `qwen`); the y cap stays at the
  observed 128. Inbound poses keep the server's fractional coordinates.

## Profile synchronisation (`progress` / `save_progress`)

- `get_progress` (no fields) → `{"type":"progress","index":N,"total":T,"data":"…"}`.
  `data` is **base64 of a slice of one gzip stream**; concatenating the pages in
  `index` order and gunzipping yields a single JSON profile.
- **Empty-progress sentinel**: `{"type":"progress","index":0,"total":0,"data":""}`
  means the account has no saved profile yet (new account/reset state); the
  official client logs `Progress: empty sentinel (new account)` and keeps no
  profile. The live 2026121602 server returned this sentinel (along with
  `joined.revision: 0` and an empty `block_snapshot_cells`) for `qwen` on
  2026-12-18. This client emits `NetEvent::InventoryEmpty` and shows an
  explicit empty-progress state instead of waiting for pages forever.
- Pages are **not** adjacent to the request: in `logs/join.log` the request is
  frame 11 and the first page frame 90, with keepalive pings in between. The
  last capture (2026-12-15) had `total: 113`, indices `0..112`, pages of
  6 340–10 000 base64 chars.
- gzip header is `1f 8b 08 00` + mtime 0 + `XFL=04` + `OS=ff` (maximum
  compression, unknown OS — flate2/miniz_oxide style).
- Measured profiles are far bigger than this file used to claim (241 657 B):
  the 2026-12-15 download inflated to **6 611 855 bytes / 26 top-level keys**
  (`arts` 4 703 294 B, `book` 1 908 342 B, `inventory` 2 828 B, …); the copy
  the official client uploaded in the same session was 6 797 492 bytes with
  the same 26 keys. Treat the size as account-dependent, not a constant.
- Build `2026121602` post-wipe live check (2026-12-18): `qwen`'s profile was
  27 pages / ~1.24 MB inflated with 26 top-level keys, `inventory.main` had
  **45 slots** (up from 36 in 1207), `inventory` had 20 keys (the 1207 19 plus
  `door_keys`), and 0 non-empty stacks. The 1602 `save_progress` upload in the
  capture also has 45 main slots and `door_keys` (and 25 top-level keys on the
  wiped account).
- The official client uploads the whole document back as `save_progress`
  pages (`index`/`total`/`data`, 126–127 pages, 947 KB gzipped) roughly every
  12 s while playing, and the server answers `{"type":"progress_saved"}` with
  no fields. Those pages are a separate stream from `progress` pages.
- A stale upload is rejected: `logs/block_places.simple.log` holds
  `{"type":"progress_rejected","reason":"invalid account checkpoint"}`. The
  client in this repo only ever **reads** `progress` and never sends
  `save_progress`.
- Page payloads are ~10 KB base64 → frames stay under the 16384-byte cap.

## Commands (no command packet)

Build `2026121207` has **no command packet**. Commands are intended to be sent
to the server as ordinary chat: the only client chat channel is `channel_chat`,
and `/`-prefixed text is forwarded on it. The reference client
(`pebble-re/client/app.py`'s `execute_command`) does exactly this — `/` text
goes out as a **global** `channel_chat` (`client/README.md`: "Outgoing text
beginning with `/` is also sent as global `channel_chat` text").

Capture evidence (`packets.log`, 2026-12-16, official client with heavy
`/realm` use): **no command frame and no `channel_chat` containing `/` text
appears**. The captured `/realm` actions instead show the official client's own
dispatcher (`0x1400685e0`) issuing `join`, `lookup_dimensions`, `watch_realms`,
`peek_realm` and `about_dimension` frames. So the capture does not expose a
command packet; this client still forwards `/...` as chat per the requested
protocol.

This client's convention:

- `;` is the **local** command prefix (never sent): `;help`, `;commands`,
  `;list`, `;realm [name]`, `;pose`, `;pos`, `;seed`, `;fly`, `;kill`, `;spawnpoint`,
  `;tp <x> <y> <z> [yaw pitch]` (`~` relative), `;dim home|hall`, `;home`,
  `;say`, `;clearchat`, `;inv`, `;save`, `;load`, `;quit`, plus pose shortcuts.
- Plain text **and every `/command`** (including `/commands`, `/realm`, `/dim`,
  `/effect`, `/creative`, …) are forwarded verbatim as `channel_chat` with
  `global: true`; slash commands are not intercepted.
- `;realm` with no argument prints the current realm and the public dimension
  titles (from server `realms`, `dimension_directory`, `dimension_entries`);
  `;realm NAME` resolves a title case-insensitively (or a key) and sends
  `join {"kind":"dimension","key":…}` — matching the captured `/realm`
  behaviour (the official client resolves locally and sends `join`, not chat).
- Known official commands typed with `;` that this client cannot perform
  (`;give`, `;gamemode`, `;msg`, …) print a local "not available" line.

## Chat

### Client → server: `channel_chat`

The first client chat frame in any capture (2026-12-15, official client via
`tools/proxy.py`; plain text passes through the proxy, only `/commands` are
eaten by default):

```json
{"type":"channel_chat","text":"hello test","global":true,"look":223884289}
```

- `text` is the message body, sent as one JSON frame (no length prefix).
- `global: true` in the only captured message; `false` is never observed.
- `look` is the sender's own avatar id: it equals the `look` the same client
  sent 17 s earlier in `{"type":"outfit","outfit":{…},"look":223884289}`.
  The value is **client-chosen, not server-assigned** — the same id appears in
  its `{"type":"publish_head_look","look":223884289}` frame, and the server's
  `player_head_look` reply to us simply echoes it back. A client that never
  picks a look has nothing to send here; whether `0` or an omitted field is
  accepted is unverified.
- The community tag catalog lists several client chat tags (`chat`,
  `channel_chat`, `direct_chat`); the official client uses **`channel_chat`**.

### Server → client: `styled_chat`

Every message (own and foreign) arrives in one shape:

```json
{"type":"styled_chat",
 "from":{"id":"292968b4…","name":"88Fruits","realm":{"kind":"home","owner":"292968b4…"}},
 "text":"Wait true, asking for a friend.",
 "global":true,
 "look":690048092}
```

- Fields are exactly `type`, `from{id,name,realm}`, `text`, `global`, `look`
  in all 9 captured frames.
- **The server echoes your own message back** — same `text`, `global` and
  `look`, with `from` = your player and `from.realm` = the realm you sent it
  from. Captured latency: send `16:03:03.451` → echo `16:03:03.571` (120 ms).
  A client that also renders a local copy shows every own line twice.
- All observed frames are `global:true`; `from.realm` is the realm the message
  was sent from, not always ours (the hall capture shows home-realm senders).
- `look` is the sender's avatar id, the same value `outfits` reports for that
  player.

### Server → client: `chat` (plain form)

A live probe of this client (2026-12-15, same build) received the plain form
instead of `styled_chat`, including for its own echo:

```json
{"type":"chat",
 "from":{"id":"eed1cd23…","name":"qwen","realm":{"kind":"hall"}},
 "text":"pebble probe 1797323175"}
```

- Fields are only `type`, `from{id,name,realm}` and `text` — no `global`,
  `look` or `style`.
- The server appears to choose this form for clients that have not requested
  head looks / name styles; accept both shapes. Treat a missing `global` as
  `true` and a missing `look` as `0`.
- This was observed live while joining the hall and sending poses; the capture's
  official client always received `styled_chat`, so every recorded frame still
  uses that form.

### Other chat-shaped frames

The reference client (`pebble-re/client/`) accepts more than the two captured
forms, and so does this client:

- `supporter_chat` — the styled variant; same fields as `styled_chat`.
- `channel_chat` (S→C) — a server-relayed `channel_chat`. `global` selects the
  global channel; `friends:true` marks the friends channel.
- **Sender-less notices** — a `styled_chat` (or `chat`) with no `from`, or with
  an empty `from.name`, is a server notice, not a malformed chat line. Render
  its `text` as a system line.
- `join_leave` — `{name, joined, first?}`; render `"<name> joined/left the
  server"`. `first:true` appears on a player's first join.
- `death_notice` — render as a death line (`text` or `message`).

Only `styled_chat`/`chat` are captured from the real server; the others come
from `pebble-re/client/`'s accepted set and the type catalog. Treat them as
receive-side tolerance, not as captured traffic.

### Delivery scope (what a session actually receives)

Receive is **not** broken: the same client that "saw no chat" in its home world
received 7 of 7 messages sent by a player standing in the hall (2026-12-15
live probe). What varies is *who the server delivers to*:

| recipient realm | sender realm | delivered? | evidence |
| --------------- | ------------ | ---------- | -------- |
| hall            | hall         | yes        | 7/7 live messages (`hayattgd` in hall) |
| hall            | home         | yes        | `MillieMoo`, `ABuREmdet_orange6`, `roady` in `packets.log` |
| home            | home         | yes        | `Im_Trying` → `qwen`'s home in `logs/join.log` (16:04:50) |
| home            | hall         | **no**     | 5 live windows, ~25 min total, 11–23 roster entries, zero frames |

So a hall session hears everything, while a home session did not hear hall
senders in any probe. The upstream `docs/CHAT_RESEARCH.md` also states that one
connection cannot establish the recipient set, so the exact rule (realm-local
plus hall, sender-location vs `from.realm`, or a per-session subscription) is
**not established**. Do not "fix" receiving by fabricating fields: every
client-controllable trigger was ruled out live — `client_info` before/after
`join`, `get_player_heads`, `publish_head_look`, `outfit`, `look` in
`channel_chat`, `watch_realms` of the hall, and a replay of all 62 captured
C→S frames. The `chat` vs `styled_chat` split is server-side per session (the
official client's 1207 send latch is `app+0x6215`, see
`docs/CHAT_RESEARCH.md`), not something a recipient can request.

A live check on 2026-12-16 (`session_receives_global_chat_in_the_hall`) joined
the hall, sent one `channel_chat` and received its own `styled_chat` echo in
about two seconds, so the receive path and `global:true` send are working; the
missing home messages are the routing above, not a decode bug. This client
renders every `chat`/`styled_chat` frame it is sent and never echoes locally.
To watch the public conversation,
join the hall (`--online --hall`) instead of the home world; a home session
only sees what is said into that home world.

### `joined` in the hall

The hall's `joined` has no `terrain` field and a `null` seed:

```json
{"type":"joined","editable":false,"realm":{"kind":"hall"},"revision":1351,"seed":null}
```

A codec that requires `terrain` drops the frame and the session looks dead;
treat it as optional (`0` when absent). `editable:false` means `edit_blocks`
for the hall realm is pointless (the server answers
`Join that world before asking for its chests.` style errors for unrelated
queries too). Whether hall coordinates use the same wrap size as a home realm
is unverified — no packet carries bounds, so `--world-size` remains the only
control.

### `name_styles`

```json
{"type":"name_styles","players":[{"id":"dc35bad8…","style":"gold"}]}
```

Sent once right after `welcome`; `players` is `[]` when nobody has a style.
`style` is a colour name (`gold` observed).

The committed captures contain only `styled_chat` (the plain live `chat` form
is documented above). No capture contains `supporter_chat`, a sender-less
notice, S→C `channel_chat`, `direct_chat` or `confirmation`; those are accepted
on receive for tolerance.

## Inventory (inside the profile)

There is no inventory message: item stacks live in the `progress` profile
under `inventory` (2 828 bytes of the ~6.6 MB document). Read it with
`get_progress`; never upload `save_progress` (see above).

Schema measured on account `qwen` (2026-12-15, build 1207). The profile has
26 top-level keys; `inventory` holds 19:

```
armor backpack bottles campfire_pork cape cart chests coins containers
lantern main next_id pouch production quiver ring sel shield wallet
```

Build `2026121602` adds `door_keys` (`null` on the wiped account), making 20
inventory keys; `pebble-re/docs/ITEMS.md` §2.5.7 notes the 1602 item id space
is 256–749 (650–749 new, 625 renamed Magnetic Dust), while block and item
registries stay separate.

`pebble-re/docs/ITEMS.md` §1.4 recovers the `Inventory` struct as 18 fields and
names 16 of them; the capture has all 16 plus `campfire_pork`, `chests` and
`next_id`, so build `2026121207` carries one more field than the `…03` docs
describe.

| field        | value                                                     |
| ------------ | --------------------------------------------------------- |
| `main`       | 36 slots in 1207, **45 slots in 1602**; `{id,n,data}` (+ optional `mat`, `trim`) |
| `sel`        | `5` (hotbar index; see open questions)                     |
| `containers` | `{"2": […50 slots…]}`                                      |
| `chests`     | `[]` — chest *contents* come from `get_chests`/`open_chest` |
| `coins`      | `0`, `next_id` `6`                                         |
| empty slot   | `{"id":0,"n":0,"data":0}`                                  |

Item ids seen: `9, 51, 52, 286, 287, 321, 322, 341, 346, 347, 553, 569`
across 48 non-empty stacks; counts `n` go up to 61, and id `347` fills 34
slots.

Slot shape and field order follow `SavedStack` from
`pebble-re/docs/ITEMS.md` §1: `id`, `n`, `data`, `trim`, `mat`,
`surface_style`, `origin`, `cosmetic`, with absent optional fields omitted —
which is exactly what the profile shows (`main[3]` is
`{"data":21,"id":322,"n":1,"mat":28}`, no `trim`/`origin`).

Cross-checks from the same session (they pin down slot order, not the values):

- `inventory.armor` is a 4-element array in the same order as `outfit.armor`
  (`ITEMS.md` §3.3: head/chest/legs/feet), and both index 0 held the same id
  `558`. Their contents differ because `progress` is a saved snapshot while
  `outfit` is live (`outfit.armor` had feet id `307` where the snapshot still
  had an empty slot).
- `outfits[].held.id` is the stack a player is holding (ids `355`, `569`,
  `276`, `2`). The server never sends your own outfit, so `held` cannot be
  cross-checked against `main[sel]` here — `sel` as the hotbar index remains
  the one inference.

`ITEMS.md` §2.2 is explicit that **blocks and items are separate registries**
(block name table vs item name table), which is counter-evidence to the early
`id == state >> 6` guess — ids `51`/`52` appearing in both spaces is most
likely coincidence. There is no offline numeric id→name table in this repo
(`ITEMS.md` §4’s table lives in the Windows string dump), so the client must
show raw ids.

## Movement, presence, keepalive

| message                                     | direction | cadence (capture)                     | fields                                                       |
| ------------------------------------------- | --------- | ------------------------------------- | ------------------------------------------------------------ |
| `pose_motion`                               | C→S       | ~10 Hz (48 in 4.65 s)                 | `position:[x,y,z]`, `yaw`, `motion` (u64, see below)         |
| `poses_moving`                              | S→C       | ~20 Hz (390 frames)                   | `players:[{id,position,yaw}]`, parallel `motions:[u64]` decoded to poses (`Pose::from_motion`) and rendered as scaled capsules; `motion` has no sit/crawl/ride bit (see below) |
| `outfits`                                   | S→C       | ~0.35 s                               | `players:[{id,outfit:{look,held,armor[],shield,…}}]`         |
| `get_player_head_look` / `player_head_look` | C→S / S→C | one per roster player, ~108 ms apart  | `owner` / `owner`, `look`                                    |
| `ping` / `pong`                             | C→S / S→C | bursty (73 gaps ≤ 1 s, one 9.5 s gap) | `nonce` (u64)                                                |

`pong.nonce` matches a previously sent `ping.nonce` in every observed case, but
**not always exactly**: 69/73 pongs carried `ping.nonce + 1`, 4 carried it
unchanged. Treat `pong` as an ACK; the exact rule is an open question.

### `pose_motion.motion` (u64)

Static analysis of the official encoder (`0x1402f33f0`, serializer
`0x141124500`) and the reference client
(`pebble-re/client/protocol.py`) recover the 14-byte Motion layout packed into
the u64:

| bits    | field                                                        |
| ------- | ------------------------------------------------------------ |
| 0..7    | action/swing counter (`world+0x61e8`)                        |
| 8..15   | primary flags (sneaking, sprinting, moving, blocking, using item, swinging, holding right/left) |
| 16..23  | signed head pitch in degrees (round and clamp to -90..90)    |
| 24..35  | held-item descriptor nibbles                                 |
| 36..39  | hurt/event counter low nibble                                |
| 40      | dead flag                                                    |
| 41      | activity flag                                                |
| 42..47  | secondary flags (airborne, flying, swimming, …)              |
| 48..63  | `(world_time_ms % 65535) + 1`                                |

**There is no official sit/crawl/ride bit.** The official client keeps those
in separate simulation state; minecart riding is carried by
`ride_vehicle`/`vehicle_moved`. Only swimming is observable on the wire
(`MOTION2_SWIMMING`, bit 44). Captures show the server relaying `motion`
verbatim to peers; it does not validate the stage bits.

This client still makes every pose visible on the wire (`src/pose.rs`) by using
fields the server relays unchanged:

| pose  | wire encoding in `motion`                                  |
| ----- | ---------------------------------------------------------- |
| stand | stage 0, no flags                                          |
| swim  | `MOTION2_SWIMMING` (bit 44), stage 0                       |
| sit   | `pose_stage` = 1 (bits 45..47)                             |
| crawl | primary sneak flag (bit 8) **and** `pose_stage` = 2        |
| ride  | `pose_stage` = 3                                           |

The stage values are a **client convention**: the official encoder fills those
three bits from the item-use stage (`world+0x61eb` low 3 bits). They are not
capture-verified pose semantics, but they are the only free fields in the u64
and the server does not validate them. `net_pose` sends immediately when the
pose changes, in addition to the ~10 Hz movement update.

## Message inventory (92 types observed)

Client → server (45): `about_dimension channel_chat client_info clock
close_chest edit_blocks find_bottle get_auction get_bed_claims
get_block_snapshot get_chests get_furnaces get_ground_items get_hung_pictures
get_paintings get_player_head_look get_player_heads get_progress
get_realm_props get_shared_books get_signs get_vehicles hello join
leaderboard leaving list_realms living_mobs lookup_dimensions milestone
open_chest outfit peek_realm ping portal_closed portal_lead portal_opened
pose_motion publish_head_look save_progress shop_ask vitals watch_realms
wearing`

Server → client (54): `auction_board bed_claims block_snapshot_cells
blocks_changed chat chest_committed chest_opened chests chests_changed clock
dimension_about dimension_added dimension_directory dimension_entries dungeon
friends friends_page furnaces game_mode grave_owned ground_items hung_pictures
join_leave joined leaderboard mob_roles name_styles operator outfits
painting_shared player_head_look player_heads pong portal_closed portal_lead
portal_opened poses poses_moving preview_clock progress progress_saved
realm_peek realm_props realms recent_paintings roster shared_book shop_state
signs styled_chat vehicles watched_poses wearing welcome`

`operator` and `game_mode` (S→C) come from `tools/proxy.py`'s forced-mode
injection, not from the real server, so treat them as tooling artefacts.

Run `python3 tools/schema_report.py logs/*.log` for the full field schema of
every type, including ones not listed above. Types seen by the community but not
by this capture (`mob_*` combat, `voice*`, `error` variants, page
variants like `block_snapshot_page`) remain undocumented here.

## Notable small messages

```json
{"type":"client_info","install":"1ea2ee6e…","platform":"windows-x64"}
{"type":"vitals","dead":false,"night":false,"placed":0}
{"type":"clock","clock":{"time":…,"sky":…,"left":…,"spell":…,"spell_left":…}}
{"type":"leaving","why":"title"}
{"type":"milestone","stage":"got_control"}
{"type":"outfit","outfit":{"look":847038038,"left":true}}
{"type":"living_mobs","realm":{…},"lives":[{"id":16,"kind":0,"kit":0,
 "p":[120.7,65.6,69.1],"dungeon":false}]}
{"type":"portal_opened","portal":{"id":9223372036854775808,
 "tint":[150,150,162],"shape":{"kind":"stand","stands":[[281,85,361]],
 "axis":1}},"fresh":false}
```

`realm_props.entries[].prop` is a **JSON-encoded string** (double-encoded):

```json
{ "position": [273, 99, 362], "prop": "{\"kind\":\"Items\",\"y\":0.5,…}" }
```

## Divergences from `pebble-re` docs

| topic                          | community docs (build …03/04)          | capture / live check (build …07)             |
| ------------------------------ | -------------------------------------- | -------------------------------------------- |
| `cells` payload                | 6-varint LEB128 stream (`WORLD.md` §5) | fixed 7-byte records + 9-byte extended (`y` bit 7) records (see above) |
| styled chat type               | `chat_styled` (`PROTOCOL.md` catalog)  | `styled_chat`                                |
| client chat tag                | `chat` (catalog also lists `channel_chat`) | `channel_chat` with `text`/`global`/`look` |
| name style type                | `chat_name_styles`                     | `name_styles`                                |
| `friends` / `roster` direction | listed as client messages              | both observed **server → client**            |
| `living_mobs` field            | `live`                                 | `lives` (array of `{id,kind,kit,p,dungeon}`) |
| handshake credential           | "no web-API token is validated"        | server errors without `invite`/`reconnect`   |
| example `home_terrain`         | 8                                      | 9 (seed `10320515551699904068`)              |
| `pong` nonce                   | not covered                            | usually `ping.nonce + 1`                     |

## Open questions

- Exact `pong` nonce rule (echo vs `+1`).
- `pose_motion.motion` — a u64 that changes every frame; not a float bitcast.
- `variant` (var) semantics: for doors it is `rotation (0–3) + 4 × open`
  (observed `2↔6`, `0↔4`, `5↔1`); fresh placements use var 0 except the
  flower (var 4). Rotation semantics for other blocks (e.g. the
  pre-existing torch `642` with var 2) are still unknown.
- World bounds (`x`/`z` up to at least 363; `home_size` is exposed by
  `RealmPeekPage` per the community notes).
- Snapshot paging: `complete:false` and `block_snapshot_page` never observed.
- Whether `invite` can be self-issued or must come from `/api/game-login`.
- Voice payloads and their codec (`voice`, `voice_listen`).
- Chat: is `channel_chat.look` required (does the server accept it omitted or
  `0`)? What does `global:false` do? Is there a length limit on `text`?
  Recipient selection is also open: whether a home session ever receives a
  hall sender needs two simultaneous official clients (see "Delivery scope").
- Inventory: `sel` as hotbar index is inferred from one profile (`5`); confirm
  by switching slots in the official client and diffing `sel` between two
  `save_progress` uploads. The numeric item-id → name/blocks mapping still has
  no offline source.
