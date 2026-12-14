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
{"type":"hello","version":4,"name":"qwen","invite":null,
 "reconnect":"<64-hex token>","build":2026121207}
```

The server rejects a tokenless handshake (verified live, build 2026121207):

```json
{"type":"error","message":"send one invite or reconnect credential"}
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
- Token rotation: the community captures show `welcome` issuing a *fresh* token
  per session; our capture and both live runs returned the *same* token. Always
  use the newest one and treat rotation as expected.

### 2. `welcome`

```json
{"type":"welcome","version":4,
 "player":{"id":"eed1cd…beb1","name":"qwen","realm":{"kind":"hall"}},
 "reconnect":"<64-hex token>","home_seed":10320515551699904068,
 "home_terrain":9,"mirror":false}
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

| offset | size | field | type   |
|-------:|-----:|-------|--------|
|      0 |    2 | `x`   | u16 LE |
|      2 |    2 | `z`   | u16 LE |
|      4 |    1 | `y`   | u8 (grows upward) |
|      5 |    2 | `state` | u16 LE |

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
3. Column pairs differ by exactly 16 in `state`, i.e. material 200 → 201
   (dirt under grass), matching `state = material << 4 | variant`.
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
- Observed states: `0`, `320` (material 20), `3202/3206` (material 200),
  `3218/3222` (material 201), `3207/3223`. Layout is `material << 4 | variant`
  (`src/blocks.rs::from_pebble_state`); the meaning of `variant` (2/6/7 seen on
  otherwise identical dirt/grass columns) is still open.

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

| message | direction | cadence (capture) | fields |
|---|---|---|---|
| `pose_motion` | C→S | ~10 Hz (48 in 4.65 s) | `position:[x,y,z]`, `yaw`, `motion` (u64, semantics unknown) |
| `poses_moving` | S→C | ~20 Hz (390 frames) | `players:[{id,position,yaw}]`, `motions:[]` (parallel array) |
| `outfits` | S→C | ~0.35 s | `players:[{id,outfit:{look,held,armor[],shield,…}}]` |
| `get_player_head_look` / `player_head_look` | C→S / S→C | one per roster player, ~108 ms apart | `owner` / `owner`, `look` |
| `ping` / `pong` | C→S / S→C | bursty (73 gaps ≤ 1 s, one 9.5 s gap) | `nonce` (u64) |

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
{"position":[273,99,362],"prop":"{\"kind\":\"Items\",\"y\":0.5,…}"}
```

## Divergences from `pebble-re` docs

| topic | community docs (build …03/04) | capture / live check (build …07) |
|---|---|---|
| `cells` payload | 6-varint LEB128 stream (`WORLD.md` §5) | fixed 7-byte records (see above) |
| styled chat type | `chat_styled` (`PROTOCOL.md` catalog) | `styled_chat` |
| name style type | `chat_name_styles` | `name_styles` |
| `friends` / `roster` direction | listed as client messages | both observed **server → client** |
| `living_mobs` field | `live` | `lives` (array of `{id,kind,kit,p,dungeon}`) |
| handshake credential | "no web-API token is validated" | server errors without `invite`/`reconnect` |
| example `home_terrain` | 8 | 9 (seed `10320515551699904068`) |
| `pong` nonce | not covered | usually `ping.nonce + 1` |

## Open questions

- Exact `pong` nonce rule (echo vs `+1`).
- `pose_motion.motion` — a u64 that changes every frame; not a float bitcast.
- `variant` low nibble of `state` (2 vs 6 vs 7 on identical materials).
- World bounds (`x`/`z` up to at least 363; `home_size` is exposed by
  `RealmPeekPage` per the community notes).
- Snapshot paging: `complete:false` and `block_snapshot_page` never observed.
- Whether `invite` can be self-issued or must come from `/api/game-login`.
- Voice payloads and their codec (`voice`, `voice_listen`).
