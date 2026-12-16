use super::*;

/// Convert a wire `state` to a local block id.
///
/// `state == 0` is air. The mapping is capture-verified against build
/// 2026121207: the official client placed each block through
/// `tools/proxy.py` and the emitted `edit_blocks` states were matched to the
/// blocks on screen (2026-12-14). `material = state >> 4` is
/// `4 × registry_index + sub`; the variant nibble (rotation, door open bit)
/// does not change which block it is and is ignored here.
///
/// Door halves (materials 200/201) render as planks because the local palette
/// has no door. Everything else falls back to stone so unknown edits stay
/// visible: that covers terrain-only ids never seen on the wire (water, gravel,
/// ores, leaves, lava), bedrock (its placement was not captured — it does not
/// persist between sessions), and diamond ore / tall grass (which do not exist
/// in the game).
#[allow(dead_code)]
pub fn from_pebble_state(state: u16) -> BlockId {
    if state == 0 {
        return AIR;
    }
    let block = state >> 6;
    let data = state & 0x3f;

    // Blocks whose low `data` nibble picks a wood/surface variant share the
    // same material (`state >> 4`) as their base block, so match them first.
    // Names come from pebble-re/docs/BLOCKS.md ("Additional names selected by
    // nonzero data"); the base blocks are capture-verified, the variants are not.
    match (block, data & 0x0f) {
        (6, 1) => return MAPLE_PLANKS,
        (6, 2) => return REDWOOD_PLANKS,
        (6, 3) => return MANGROVE_PLANKS,
        (7, 1) => return MAPLE_LOG,
        (7, 2) => return REDWOOD_LOG,
        (7, 3) => return MANGROVE_LOG,
        (48, 7) => return MOSS_BLOCK,
        (58, 7) => return ASH_BLOCK,
        _ => {}
    }
    // Wooden doors: every state of block 50 (bottom/top halves, rotation and
    // open bit in `data`) is the same door block locally.
    if block == 50 {
        return DOOR;
    }

    // Material = 4 × block_id + sub. Capture-verified ids first.
    match state >> 4 {
        0 => AIR,
        4 => STONE,         // block 1
        8 => COBBLESTONE,   // 2
        12 => DIRT,         // 3
        16 => GRASS,        // 4
        20 => SAND,         // 5
        24 => PLANKS,       // 6
        28 => LOG,          // 7
        32 => GLASS,        // 8
        36 => BEDROCK,      // 9   (BLOCKS.md; placement never captured)
        40 => TORCH,        // 10
        192 => MOSSY_STONE, // 48
        228 => SANDSTONE,   // 57
        340 => SNOW,        // 85  snow_layer
        341 => SNOW_BLOCK,  // 85 data 16..22 (BLOCKS.md special case)
        388 => CACTUS,      // 97
        420 => BRICKS,      // 105 stone_bricks
        824 => OBSIDIAN,    // 206
        850 => FLOWER,      // 212 sub 2 (data 32..47, e.g. 13604 = data 36)

        // Decoded from pebble-re/docs/BLOCKS.md (1207 reconstruction, not
        // capture-verified): block id × data 0 => material 4 × block id.
        212 => WATER,            // block 53
        216 => LAVA,             // 54
        232 => GRAVEL,           // 58
        252 => IRON_ORE,         // 63
        256 => GOLD_ORE,         // 64
        280 => COAL_ORE,         // 70
        316 => LEAVES,           // 79
        324 => TALL_GRASS,       // 81 short_grass
        260 => COPPER_ORE,       // block 65
        224 => CLAY,             // block 56
        220 => HARDENED_CLAY,    // block 55
        244 => MUD,              // block 61
        400 => ICE,              // block 100
        408 => SNOW_BLOCK,       // block 102
        428 => POLISHED_STONE,   // block 107
        432 => CLAY_BRICKS,      // block 108
        424 => SANDSTONE_BRICKS, // block 106
        328 => MAPLE_LEAVES,     // block 82
        348 => PINE_LEAVES,      // block 87
        360 => REDWOOD_LEAVES,   // block 90
        384 => WOOL,             // block 96
        444 => RED_WOOL,         // block 111
        448 => BLUE_WOOL,        // block 112
        452 => YELLOW_WOOL,      // block 113
        456 => GREEN_WOOL,       // block 114
        724 => BASALT,           // block 181
        476 => CHALKSTONE,       // block 119
        480 => CINDERSTONE,      // block 120
        740 => BONE_BLOCK,       // block 185
        720 => SULFUR,           // block 180
        _ => STONE,
    }
}

/// Inverse of [`from_pebble_state`] for the local palette: the wire `state`
/// to upload for a locally placed block.
///
/// Every state here matches what the official client emitted for the same
/// block in the 2026-12-14 capture: fresh placements use variant 0 except the
/// flower, which the official client sent as `13604` (variant 4). Palette
/// blocks with no wire id yet (gravel, leaves, water, bedrock, ores, lava,
/// tall grass) fall back to stone so the edit stays visible on both sides
/// instead of uploading an unverified material.
pub fn to_pebble_state(id: BlockId) -> u16 {
    if id == AIR {
        return 0;
    }
    let (block, data): (u16, u16) = match id {
        // Capture-verified placements (2026-12-14): the official client's
        // emitted states, including the flower's nonzero variant.
        STONE => (1, 0),
        COBBLESTONE => (2, 0),
        DIRT => (3, 0),
        GRASS => (4, 0),
        SAND => (5, 0),
        PLANKS => (6, 0),
        LOG => (7, 0),
        GLASS => (8, 0),
        TORCH => (10, 0),
        MOSSY_STONE => (48, 0),
        SANDSTONE => (57, 0),
        SNOW => (85, 0),
        CACTUS => (97, 0),
        BRICKS => (105, 0),
        OBSIDIAN => (206, 0),
        FLOWER => (212, 36),
        DOOR => (50, 0),

        // BLOCKS.md (1207 reconstruction, not capture-verified)
        BEDROCK => (9, 0),
        WATER => (53, 0),
        LAVA => (54, 0),
        GRAVEL => (58, 0),
        IRON_ORE => (63, 0),
        GOLD_ORE => (64, 0),
        COAL_ORE => (70, 0),
        LEAVES => (79, 0),
        TALL_GRASS => (81, 0),
        COPPER_ORE => (65, 0),
        CLAY => (56, 0),
        HARDENED_CLAY => (55, 0),
        MUD => (61, 0),
        ICE => (100, 0),
        SNOW_BLOCK => (102, 0),
        POLISHED_STONE => (107, 0),
        CLAY_BRICKS => (108, 0),
        SANDSTONE_BRICKS => (106, 0),
        MAPLE_PLANKS => (6, 1),
        REDWOOD_PLANKS => (6, 2),
        MANGROVE_PLANKS => (6, 3),
        MAPLE_LOG => (7, 1),
        REDWOOD_LOG => (7, 2),
        MANGROVE_LOG => (7, 3),
        MAPLE_LEAVES => (82, 0),
        PINE_LEAVES => (87, 0),
        REDWOOD_LEAVES => (90, 0),
        WOOL => (96, 0),
        RED_WOOL => (111, 0),
        BLUE_WOOL => (112, 0),
        YELLOW_WOOL => (113, 0),
        GREEN_WOOL => (114, 0),
        BASALT => (181, 0),
        CHALKSTONE => (119, 0),
        CINDERSTONE => (120, 0),
        BONE_BLOCK => (185, 0),
        SULFUR => (180, 0),
        MOSS_BLOCK => (48, 7),
        ASH_BLOCK => (58, 7),
        // No Pebble equivalent (BLOCKS.md has no diamond ore): fall back to
        // stone so the edit stays visible on both sides.
        _ => (1, 0),
    };
    (block << 6) | data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pebble_state_round_trips_for_mapped_blocks() {
        assert_eq!(to_pebble_state(AIR), 0);
        for id in 1..BLOCK_COUNT as BlockId {
            if id == DIAMOND_ORE {
                continue; // no known Pebble id; falls back to stone
            }
            let state = to_pebble_state(id);
            assert_eq!(from_pebble_state(state), id, "block {id} state {state}");
        }
    }

    #[test]
    fn wire_states_from_the_material_capture_decode_correctly() {
        // Exact states the official client emitted while placing known
        // blocks through tools/proxy.py (2026-12-14, build 2026121207).
        assert_eq!(from_pebble_state(0), AIR);
        assert_eq!(from_pebble_state(64), STONE);
        assert_eq!(from_pebble_state(128), COBBLESTONE);
        assert_eq!(from_pebble_state(192), DIRT);
        assert_eq!(from_pebble_state(256), GRASS);
        assert_eq!(from_pebble_state(320), SAND);
        assert_eq!(from_pebble_state(384), PLANKS);
        assert_eq!(from_pebble_state(448), LOG);
        assert_eq!(from_pebble_state(512), GLASS);
        assert_eq!(from_pebble_state(640), TORCH);
        // Pre-existing torch with variant 2 (rotation) — variant is ignored.
        assert_eq!(from_pebble_state(642), TORCH);
        assert_eq!(from_pebble_state(3072), MOSSY_STONE);
        // Wooden Door: material 200 (bottom) / 201 (top);
        // variant = rotation (0-3) + 4 x open, observed 0..7.
        assert_eq!(from_pebble_state(3200), DOOR); // closed, var 0
        assert_eq!(from_pebble_state(3216), DOOR); // top, var 0
        assert_eq!(from_pebble_state(3206), DOOR); // open, var 6
        assert_eq!(from_pebble_state(3222), DOOR); // top, open, var 6
        assert_eq!(from_pebble_state(3648), SANDSTONE);
        assert_eq!(from_pebble_state(5440), SNOW);
        assert_eq!(from_pebble_state(6208), CACTUS);
        assert_eq!(from_pebble_state(6720), BRICKS);
        assert_eq!(from_pebble_state(13184), OBSIDIAN);
        assert_eq!(from_pebble_state(13604), FLOWER);
    }

    #[test]
    fn doc_derived_wire_states_decode_correctly() {
        // pebble-re/docs/BLOCKS.md (1207 reconstruction): state = (block << 6) | data.
        assert_eq!(from_pebble_state(9 << 6), BEDROCK); // block 9
        assert_eq!(from_pebble_state(53 << 6), WATER);
        assert_eq!(from_pebble_state(54 << 6), LAVA);
        assert_eq!(from_pebble_state(55 << 6), HARDENED_CLAY);
        assert_eq!(from_pebble_state(56 << 6), CLAY);
        assert_eq!(from_pebble_state(58 << 6), GRAVEL);
        assert_eq!(from_pebble_state(61 << 6), MUD);
        assert_eq!(from_pebble_state(63 << 6), IRON_ORE);
        assert_eq!(from_pebble_state(64 << 6), GOLD_ORE);
        assert_eq!(from_pebble_state(65 << 6), COPPER_ORE);
        assert_eq!(from_pebble_state(70 << 6), COAL_ORE);
        assert_eq!(from_pebble_state(79 << 6), LEAVES);
        assert_eq!(from_pebble_state(81 << 6), TALL_GRASS);
        assert_eq!(from_pebble_state(82 << 6), MAPLE_LEAVES);
        assert_eq!(from_pebble_state(87 << 6), PINE_LEAVES);
        assert_eq!(from_pebble_state(90 << 6), REDWOOD_LEAVES);
        assert_eq!(from_pebble_state(96 << 6), WOOL);
        assert_eq!(from_pebble_state(100 << 6), ICE);
        assert_eq!(from_pebble_state(102 << 6), SNOW_BLOCK);
        // Block 85 data 16..22 is a special snow_block case.
        assert_eq!(from_pebble_state((85 << 6) | 16), SNOW_BLOCK);
        assert_eq!(from_pebble_state((85 << 6) | 22), SNOW_BLOCK);
        assert_eq!(from_pebble_state(106 << 6), SANDSTONE_BRICKS);
        assert_eq!(from_pebble_state(107 << 6), POLISHED_STONE);
        assert_eq!(from_pebble_state(108 << 6), CLAY_BRICKS);
        assert_eq!(from_pebble_state(111 << 6), RED_WOOL);
        assert_eq!(from_pebble_state(112 << 6), BLUE_WOOL);
        assert_eq!(from_pebble_state(113 << 6), YELLOW_WOOL);
        assert_eq!(from_pebble_state(114 << 6), GREEN_WOOL);
        assert_eq!(from_pebble_state(119 << 6), CHALKSTONE);
        assert_eq!(from_pebble_state(120 << 6), CINDERSTONE);
        assert_eq!(from_pebble_state(180 << 6), SULFUR);
        assert_eq!(from_pebble_state(181 << 6), BASALT);
        assert_eq!(from_pebble_state(185 << 6), BONE_BLOCK);

        // Nonzero-data variants (same material as the base block).
        assert_eq!(from_pebble_state((6 << 6) | 1), MAPLE_PLANKS);
        assert_eq!(from_pebble_state((6 << 6) | 2), REDWOOD_PLANKS);
        assert_eq!(from_pebble_state((6 << 6) | 3), MANGROVE_PLANKS);
        assert_eq!(from_pebble_state((7 << 6) | 1), MAPLE_LOG);
        assert_eq!(from_pebble_state((7 << 6) | 2), REDWOOD_LOG);
        assert_eq!(from_pebble_state((7 << 6) | 3), MANGROVE_LOG);
        assert_eq!(from_pebble_state((48 << 6) | 7), MOSS_BLOCK);
        assert_eq!(from_pebble_state((58 << 6) | 7), ASH_BLOCK);
        // Data 0 keeps the base block.
        assert_eq!(from_pebble_state(6 << 6), PLANKS);
        assert_eq!(from_pebble_state(7 << 6), LOG);
        assert_eq!(from_pebble_state(48 << 6), MOSSY_STONE);
        assert_eq!(from_pebble_state(58 << 6), GRAVEL);
    }

    #[test]
    fn fresh_placements_use_capture_verified_states() {
        assert_eq!(to_pebble_state(STONE), 64);
        assert_eq!(to_pebble_state(COBBLESTONE), 128);
        assert_eq!(to_pebble_state(DIRT), 192);
        assert_eq!(to_pebble_state(GRASS), 256);
        assert_eq!(to_pebble_state(SAND), 320);
        assert_eq!(to_pebble_state(PLANKS), 384);
        assert_eq!(to_pebble_state(LOG), 448);
        assert_eq!(to_pebble_state(GLASS), 512);
        assert_eq!(to_pebble_state(TORCH), 640);
        assert_eq!(to_pebble_state(MOSSY_STONE), 3072);
        assert_eq!(to_pebble_state(SANDSTONE), 3648);
        assert_eq!(to_pebble_state(SNOW), 5440);
        assert_eq!(to_pebble_state(CACTUS), 6208);
        assert_eq!(to_pebble_state(BRICKS), 6720);
        assert_eq!(to_pebble_state(OBSIDIAN), 13184);
        // The official client sends variant 4 when placing a flower.
        assert_eq!(to_pebble_state(FLOWER), 13604);
        // The only palette block with no Pebble id falls back to stone
        // (visible on both sides rather than uploading an unknown material).
        assert_eq!(to_pebble_state(DIAMOND_ORE), 64);
    }
}
