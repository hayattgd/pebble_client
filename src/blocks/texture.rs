use super::*;

/// Number of layers in `assets/voxel_texture.png`.
///
/// Layer 0 is unused; layer `n` is the tile for the block whose texture index
/// is `n`. See `tools/gen_voxel_texture.py` for the strip generator.
pub const TILE_COUNT: u32 = 62;

/// Texture-array layer for a block's top, side and bottom faces.
///
/// Most blocks use one tile on every face. Grass and logs use the extra tiles
/// for their distinctive top/side faces.
#[inline]
pub fn texture_indices(id: BlockId) -> [u32; 3] {
    match id {
        GRASS => [4, 5, 3],
        LOG => [10, 9, 10],
        MAPLE_LOG => [42, 41, 42],
        REDWOOD_LOG => [44, 43, 44],
        MANGROVE_LOG => [46, 45, 46],
        _ => {
            let tile = base_tile(id);
            [tile, tile, tile]
        }
    }
}

#[inline]
fn base_tile(id: BlockId) -> u32 {
    match id {
        AIR => 0,
        STONE => 1,
        COBBLESTONE => 2,
        DIRT => 3,
        GRASS => 4,
        SAND => 6,
        GRAVEL => 7,
        PLANKS => 8,
        LOG => 9,
        LEAVES => 11,
        WATER => 12,
        GLASS => 13,
        SNOW => 14,
        BEDROCK => 15,
        COAL_ORE => 16,
        IRON_ORE => 17,
        GOLD_ORE => 18,
        DIAMOND_ORE => 19,
        BRICKS => 20,
        LAVA => 21,
        OBSIDIAN => 22,
        SANDSTONE => 23,
        TALL_GRASS => 24,
        FLOWER => 25,
        TORCH => 26,
        MOSSY_STONE => 27,
        CACTUS => 28,
        DOOR => 29,
        COPPER_ORE => 30,
        CLAY => 31,
        HARDENED_CLAY => 32,
        MUD => 33,
        ICE => 34,
        SNOW_BLOCK => 14,
        POLISHED_STONE => 35,
        CLAY_BRICKS => 36,
        SANDSTONE_BRICKS => 37,
        MAPLE_PLANKS => 38,
        REDWOOD_PLANKS => 39,
        MANGROVE_PLANKS => 40,
        MAPLE_LOG => 41,
        REDWOOD_LOG => 43,
        MANGROVE_LOG => 45,
        MAPLE_LEAVES => 47,
        PINE_LEAVES => 48,
        REDWOOD_LEAVES => 49,
        WOOL => 50,
        RED_WOOL => 51,
        BLUE_WOOL => 52,
        YELLOW_WOOL => 53,
        GREEN_WOOL => 54,
        BASALT => 55,
        CHALKSTONE => 56,
        CINDERSTONE => 57,
        BONE_BLOCK => 58,
        SULFUR => 59,
        MOSS_BLOCK => 60,
        ASH_BLOCK => 61,
        _ => 1,
    }
}

/// Average face color, used for hotbar swatches and UI.
#[allow(dead_code)]
#[inline]
pub fn face_color(id: BlockId) -> [u8; 3] {
    def_of(id).side
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_maps_to_a_texture_layer() {
        for id in 0..BLOCK_COUNT as BlockId {
            let indices = texture_indices(id);
            for index in indices {
                assert!(
                    index < TILE_COUNT,
                    "block {id} uses texture layer {index} but the strip has {TILE_COUNT}"
                );
            }
            if id != AIR {
                assert_ne!(texture_indices(id), [0, 0, 0], "block {id} has no tile");
            }
        }
    }
}
