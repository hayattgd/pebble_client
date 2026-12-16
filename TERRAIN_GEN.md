# Pebble world generation

What is known about how Pebble generates terrain, and how this client
approximates it. Ground-truth hierarchy per `AGENTS.md`: captures in `logs/`
first, `PROTOCOL.md` second, `pebble-re/` notes third (never trusted without a
capture). Everything sourced from the `pebble-re` submodule is binary-RE
derived and marked **[RE]**. The submodule's own captures name build
`2026121204` (the `hello` example in `pebble-re/PROTOCOL.md`), so those notes
may describe an older build than our captures (`2026121207`); the exact build
is not confirmed. Most protocol and generation details should persist across
nearby builds — generator code especially, since it is not cheat-sensitive —
but treat every [RE] claim as provisional until a capture or a fresh binary
check confirms it.

## 1. The core model: world = f(seed, terrain) + edit overlay

A realm is fully determined by two integers — `seed` (u64) and `terrain`
(wire int). Both sides regenerate the base terrain locally; the server
persists only the *edit overlay*.

| wire evidence | capture |
|---|---|
| `welcome` carries `home_seed` + `home_terrain` | `logs/join.log`: seed `10320515551699904068`, terrain `9` |
| `joined` repeats `seed`/`terrain` + `revision` | same frame, revision `29` |
| `block_snapshot_cells` is a sparse overlay | 16 records / 112 bytes for the whole home world (`PROTOCOL.md`) |
| `blocks_changed` / `edit_blocks` carry `{position, state}` diffs | `PROTOCOL.md` "World synchronisation" |

Because the overlay is position-keyed, any deterministic base terrain
"works" for our client; matching the real generator only buys visual parity
with other players. That is why `src/terrain.rs` is an approximation, not a
port — the exact generator is **not reversed yet**.

Verified invariants: `joined.seed == welcome.home_seed`,
`joined.terrain == welcome.home_terrain` (`PROTOCOL.md`).

## 2. The real generator [RE] — 16-field `Terrain` record

From `pebble-re/docs/WORLD.md` §1 (serde field order, record at `0x1f37c70`):

```
pattern solids block_grid biome_cells biomes relief noise_cells octaves
persistence ridge mountains cave cave_roof_patches cave_scale trees structures
```

Reading of the fields (interpretation, **[RE/unverified]** unless noted):

| field | implied meaning |
|---|---|
| `pattern`, `solids`, `block_grid` | structural presets: skyblock, cubes, grids, pillar forests… |
| `biome_cells`, `biomes` | biome map is a first-class stage (module `src/cavebiomes.rs` exists) |
| `relief`, `noise_cells`, `octaves`, `persistence` | fBm heightfield knobs — same family as our Perlin fBm |
| `ridge`, `mountains` | ridged-noise mountain mask |
| `cave`, `cave_roof_patches`, `cave_scale` | 3D cave carving with roof protection |
| `trees`, `structures` | feature placement *inside* generation (not edits) |

Supporting facts:

- **Not a noise crate**: no `noise`/`simdnoise`/`opensimplex` in the binary's
  dependency strings; zero perlin/simplex strings in panic anchors. The
  generator is hand-rolled in the game's `src/terrain.rs`. Good for
  matchability; `fastrand-2.5.0` is the likely PRNG for shuffles/tree rolls.
- **300 terrain presets** [RE]: 30 groups × 10 rows embedded at `0x20cb008`
  (e.g. *Skyblock*, *Monolith Field* "slab height 12–36, interval 16–45
  blocks"). The `parameters` strings are descriptive only — they do **not**
  encode generator parameters.
- **terrain id → preset mapping is unverified.** Captures only show
  `terrain: 8` (community captures) and `terrain: 9` (our account). A
  candidate 44-entry `(name, int)` table at `0x20f7500` (ints `0x1…0x28`)
  might be the mapping; nothing captured proves it.
- **Dimensions add knobs** on top: the saved `Dim` record has
  `gravity hour fog poison ocean haze haunted ores mix …` [RE]; dimension
  packs place `pillar`/`statue`/`tree`/`island`/`structure` objects with
  `kind` overworld/void/sky.
- **Generator versions**: `PEBBLE_OLD_TERRAIN` env switch + a
  `terrain_version` field on the saved dimension record [RE].

## 3. Client vs server responsibilities [RE]

| data | side | evidence |
|---|---|---|
| base terrain, biomes, caves, trees, structures from `(seed, terrain)` | **client** (regenerated) | `/new world` regenerates from seed; 16-field record |
| edit overlay + `revision` | **server** (persisted, versioned) | `block_snapshot_cells`, `blocks_changed` |
| per-realm save files (`edits.json`, `dungeons.json`, `portals.json`, …) | server | save-layer panic strings |
| dimension directory | server | `dimension_directory` |

Open question worth one live probe: if a client edits a *pristine* cell to
its own generated state, does the server store a record (dumb overlay) or
drop it (server also generates)? Never tested — our `cells` live test only
touches cells already in the overlay.

## 4. This client's approximation (`src/terrain.rs`)

Deterministic Perlin fBm sampler; contract is determinism only
(`Terrain::new(seed)`, same `(x,y,z)` → same block forever, so chunks can be
regenerated and patched with the overlay).

- Height: continent fBm `0.0028` ×34 + hills `0.011` ×9 + detail `0.047` ×2
  + ridged mountain term ×38, sea level 48, clamp `1..=140`.
- Surface: sand ≤ 49, snow ≥ 86, mossy scatter, grass otherwise; sparse
  plants (grass/flower/torch) by position hash.
- Caves: two 3D noise fields, carved below a 5-block roof, deeper second
  field.
- Ores/mossy: FNV-style `hash3` per voxel with depth-scaled thresholds.
- Spawn: first dry, non-snow column in expanding rings from origin.
- Seed: the server's u64 is folded to u32 by `fold_seed` in `src/app.rs`
  (`(seed as u32) ^ ((seed >> 32) as u32)`) because `Perlin::new` takes u32 —
  **our terrain can never match the official client byte-for-byte**.

Known gaps vs the real generator: no biomes, no trees/structures, no
`pattern` presets, no dimension knobs, unknown noise algorithm, unknown
octave/persistence values.

## 5. Path to a 100% shape match (future work)

1. **Binary Ninja on `Pebble.exe`** (Windows side; the `pebble-re/_re/` BN
   tooling is set up there): xref from the `terrain.rs` panic-anchor
   addresses, decompile height/cave/biome/tree stages, recover the record
   layout and preset mapping.
2. **Ground truth**: the single-player save layer writes `world.bin.gz` —
   dumping worlds for known seeds gives exact terrain to diff a Rust port
   against; `PEBBLE_OLD_TERRAIN` isolates generator-version changes.
3. **Port** into `src/terrain.rs` as a parameter-driven generator
   unit-tested against dumped fixtures.
4. Fallback without the binary: black-box probes only leak weakly (mob y
   positions, spawn points, bed claims) — good for tuning flavour, never
   for proof.

## 6. Sources

- `pebble-re/docs/WORLD.md` — generator record, presets, client/server
  split [RE]
- `PROTOCOL.md` — welcome/joined/snapshot wire evidence (captures)
- `src/terrain.rs`, `src/app.rs` (`fold_seed`) — our approximation
- `pebble-re/_re/extracted/panic_anchors.txt` — RE footholds:
  `src/terrain.rs` at `0x01f3fabf`, `0x020fcf60`, `0x02154168`,
  `0x0216c830`, `0x0217fd30`, `0x021e5edb`; `src/terrain/beach_spawn.rs`,
  `src/terrain/spawn_camp.rs`, `src/terrain/streaming.rs`,
  `src/cavebiomes.rs`, `src/world/streamed.rs` [RE]
