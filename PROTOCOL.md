# Pebble wire protocol — verified against build 2026121207

This document is derived from **live captures of build 2026121207**
(`logs/join.log`, `logs/leave.log`) and was **round-trip verified against the
official server** by `verifies_cells_layout_against_live_server` in `src/main.rs`.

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
- [Movement, presence, keepalive](#movement-presence-keepalive)
- [Message inventory (76 types observed)](#message-inventory-76-types-observed)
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
  "build": 2026121207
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
compression, 7 bytes per edited cell, little-endian:

| offset | size | field   | type              |
| -----: | ---: | ------- | ----------------- |
|      0 |    2 | `x`     | u16 LE            |
|      2 |    2 | `z`     | u16 LE            |
|      4 |    1 | `y`     | u8 (grows upward) |
|      5 |    2 | `state` | u16 LE            |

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

> The community docs (`pebble-re/docs/WORLD.md` §5) describe `cells` as a
> "6-varint LEB128 stream". That reading only holds while every coordinate byte
> is `< 0x80`; their sample record `(67, 0, 93, 1, 65, 1539)` is exactly the
> fixed layout above (`x=67, z=349, y=65, state=3203`) with the u16 halves read
> as separate "varints". A payload containing a byte ≥ 0x80 (e.g. `ac 00` = z 172)
> breaks the varint parse.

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

The wire `state` for an edited cell packs a registry index, a sub-index and
a variant nibble: `state = (index << 6) | (sub << 4) | var`, so
`material = state >> 4` is `4 × index + sub`. The ids below are
capture-verified: the official client placed each block through
`tools/proxy.py` (2026-12-14) and the 31 emitted `edit_blocks` states
matched the operator's on-screen block list 1:1. States are for `var 0`
unless noted.

| state           | index       | block                              |
| --------------- | ----------- | ---------------------------------- |
| `0`             | 0           | air                                |
| `64`            | 1           | stone                              |
| `128`           | 2           | cobblestone                        |
| `192`           | 3           | dirt                               |
| `256`           | 4           | grass                              |
| `320`           | 5           | sand                               |
| `384`           | 6           | Oak Planks                         |
| `448`           | 7           | Oak Log                            |
| `512`           | 8           | glass                              |
| `640`           | 10          | torch (pre-existing `642` = var 2) |
| `3072`          | 48          | Mossy Cobblestone                  |
| `3200` / `3216` | 50          | Wooden Door bottom / top           |
| `3648`          | 57          | SandStone                          |
| `5440`          | 85          | Snow                               |
| `6208`          | 97          | Cactus                             |
| `6720`          | 105         | Stone Bricks                       |
| `13184`         | 206         | Obsidian                           |
| `13604`         | 212 (sub 2) | Flower (var 4)                     |

Door mechanics: a door is a two-high pair — bottom `3200+var`, top
`3216+var` — sent as both cells in one `edit_blocks` frame. Open/close
toggles bit 2 of `var` (observed `2↔6`, `0↔4`, `5↔1`). The overlay also
holds lone door halves: 185 `3222` cells form an L-line at `y65`,
`z0`/`x82` and render as a paneled wooden wall in the official client
(`logs/swappy-20261214_185724.png`).

Blocks that are **not obtainable / nonexistent**: leaves, coal/iron/gold
ore, gravel, water bucket and lava bucket cannot be picked up in creative
(official restriction); Bedrock's id is still unknown — an earlier attempt did not
persist between sessions and no placement frame was captured. Terrain-only
ids (water, ore, gravel, leaves, lava) have never been seen on the wire at
all: the wire only carries edited cells, and no capture contains a full
terrain snapshot.

Unnamed snapshot indices (decode as stone in our client):

- 39: states `2500–2503`, a 24-cell cluster at `y65`, `z187–199`
- 51: state `3264` (placed at `[96,69,47]` in the pebble-re session capture)
- 52: state `3328` (placed at `[96,69,47]` in the pebble-re session capture)
- 61: state `3904` at `[83,67,242]`
- 237: state `15185` at `[3,83,1]`

The block name table location (`%TEMP%\pebble_strings.txt:92864`, from
community RE notes) could not be re-verified here: no local copy exists,
and no capture names the blocks. These indices therefore cannot be named
offline; they decode as stone in our client until named by a capture.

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
  (`src/network.rs::RealmBounds`): outbound edits/poses wrap x/z into range
  (a y outside `0..=128` drops the upload rather than misplacing it), and
  inbound cells/edits map past half the range to negative so a cell cluster
  stays contiguous around the origin. The size comes from `--world-size`
  (default 384 = the observed home value for `qwen`); the y cap stays at the
  observed 128.

## Profile synchronisation (`progress` / `save_progress`)

- `get_progress` → `{"type":"progress","index":0,"total":7,"data":"…"}` … pages
  arrive back-to-back; `data` is **base64 of a gzip stream**.
- Concatenating pages in `index` order and gunzipping yields one JSON profile
  (241657 bytes, 26 top-level keys: `location`, `inventory`, `book`, `arts`,
  `wands`, `health`, `mana`, `home_time`, `chest_live`, …).
- gzip header is `1f 8b 08 00` + mtime 0 + `XFL=04` + `OS=ff` (maximum
  compression, unknown OS — flate2/miniz_oxide style).
- The client uploads the same document as `save_progress` pages (11 pages,
  384835 bytes inflated, identical key set) and the server answers
  `{"type":"progress_saved"}`.
- Page payloads are ~10 KB base64 → frames stay under the 16384-byte cap.

## Movement, presence, keepalive

| message                                     | direction | cadence (capture)                     | fields                                                       |
| ------------------------------------------- | --------- | ------------------------------------- | ------------------------------------------------------------ |
| `pose_motion`                               | C→S       | ~10 Hz (48 in 4.65 s)                 | `position:[x,y,z]`, `yaw`, `motion` (u64, semantics unknown) |
| `poses_moving`                              | S→C       | ~20 Hz (390 frames)                   | `players:[{id,position,yaw}]`, `motions:[]` (parallel array) |
| `outfits`                                   | S→C       | ~0.35 s                               | `players:[{id,outfit:{look,held,armor[],shield,…}}]`         |
| `get_player_head_look` / `player_head_look` | C→S / S→C | one per roster player, ~108 ms apart  | `owner` / `owner`, `look`                                    |
| `ping` / `pong`                             | C→S / S→C | bursty (73 gaps ≤ 1 s, one 9.5 s gap) | `nonce` (u64)                                                |

`pong.nonce` matches a previously sent `ping.nonce` in every observed case, but
**not always exactly**: 69/73 pongs carried `ping.nonce + 1`, 4 carried it
unchanged. Treat `pong` as an ACK; the exact rule is an open question.

## Message inventory (76 types observed)

Client → server (36): `client_info clock edit_blocks find_bottle get_auction
get_bed_claims get_block_snapshot get_chests get_furnaces get_ground_items
get_hung_pictures get_paintings get_player_head_look get_player_heads
get_progress get_realm_props get_shared_books get_signs get_vehicles hello join
leaving list_realms living_mobs lookup_dimensions milestone outfit ping
portal_lead portal_opened pose_motion publish_head_look save_progress shop_ask
vitals wearing`

Server → client (40): `auction_board bed_claim block_snapshot_cells
blocks_changed chests clock dimension_added dimension_directory dimension_entries
dungeon friends friends_page furnaces grave_owned ground_items hung_pictures
joined mob_roles name_styles operator outfits painting_shared player_head_look
player_heads pong poses poses_moving progress progress_saved realm_props realms
recent_paintings roster shared_book shop_state signs styled_chat vehicles
wearing welcome`

Run `python3 tools/schema_report.py logs/*.log` for the full field schema of
every type, including ones not listed above. Types seen by the community but not
by this capture (`chat`, `mob_*` combat, `voice*`, `error` variants, page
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
| `cells` payload                | 6-varint LEB128 stream (`WORLD.md` §5) | fixed 7-byte records (see above)             |
| styled chat type               | `chat_styled` (`PROTOCOL.md` catalog)  | `styled_chat`                                |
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
