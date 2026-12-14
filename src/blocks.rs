//! Block palette and material metadata.
//!
//! Pebble's wire `state` packs a registry index, a sub-index and a variant
//! nibble: `state = (index << 6) | (sub << 4) | var`, so `material = state >> 4`
//! is `4 × index + sub` (see the "Block ids" section of PROTOCOL.md). The ids below
//! were verified against build 2026121207 by capturing the official client
//! placing known blocks through `tools/proxy.py` (2026-12-14). The world
//! generator keeps using this local palette; `from_pebble_state` /
//! `to_pebble_state` bridge it to the wire, falling back to stone for blocks
//! the wire has never carried.

pub type BlockId = u8;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const COBBLESTONE: BlockId = 2;
pub const DIRT: BlockId = 3;
pub const GRASS: BlockId = 4;
pub const SAND: BlockId = 5;
pub const GRAVEL: BlockId = 6;
pub const PLANKS: BlockId = 7;
pub const LOG: BlockId = 8;
pub const LEAVES: BlockId = 9;
pub const WATER: BlockId = 10;
pub const GLASS: BlockId = 11;
pub const SNOW: BlockId = 12;
pub const BEDROCK: BlockId = 13;
pub const COAL_ORE: BlockId = 14;
pub const IRON_ORE: BlockId = 15;
pub const GOLD_ORE: BlockId = 16;
pub const DIAMOND_ORE: BlockId = 17;
pub const BRICKS: BlockId = 18;
pub const LAVA: BlockId = 19;
pub const OBSIDIAN: BlockId = 20;
pub const SANDSTONE: BlockId = 21;
pub const TALL_GRASS: BlockId = 22;
pub const FLOWER: BlockId = 23;
pub const TORCH: BlockId = 24;
pub const MOSSY_STONE: BlockId = 25;
pub const CACTUS: BlockId = 26;

pub const BLOCK_COUNT: usize = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderKind {
    /// Empty space.
    Air,
    /// Full cube, fully opaque.
    Opaque,
    /// Full cube, blended (water, glass).
    Transparent,
    /// Two crossed, double-sided quads (plants).
    Cross,
}

/// Palette entry for a block.
///
/// `top`/`bottom`/`alpha`/`emissive` are kept for UI swatches and future
/// effects; the texture-array renderer only needs the texture indices.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct BlockDef {
    pub name: &'static str,
    pub kind: RenderKind,
    pub solid: bool,
    pub top: [u8; 3],
    pub side: [u8; 3],
    pub bottom: [u8; 3],
    pub alpha: f32,
    /// Emissive blocks light their own surface without directional shading.
    pub emissive: bool,
}

const fn def(
    name: &'static str,
    kind: RenderKind,
    solid: bool,
    top: [u8; 3],
    side: [u8; 3],
    bottom: [u8; 3],
    alpha: f32,
    emissive: bool,
) -> BlockDef {
    BlockDef {
        name,
        kind,
        solid,
        top,
        side,
        bottom,
        alpha,
        emissive,
    }
}

pub static BLOCKS: [BlockDef; BLOCK_COUNT] = [
    // 0 air
    def(
        "Air",
        RenderKind::Air,
        false,
        [0, 0, 0],
        [0, 0, 0],
        [0, 0, 0],
        0.0,
        false,
    ),
    def(
        "Stone",
        RenderKind::Opaque,
        true,
        [126, 126, 130],
        [120, 120, 124],
        [112, 112, 116],
        1.0,
        false,
    ),
    def(
        "Cobblestone",
        RenderKind::Opaque,
        true,
        [116, 114, 112],
        [106, 104, 102],
        [98, 96, 94],
        1.0,
        false,
    ),
    def(
        "Dirt",
        RenderKind::Opaque,
        true,
        [134, 97, 68],
        [128, 92, 64],
        [120, 86, 60],
        1.0,
        false,
    ),
    def(
        "Grass",
        RenderKind::Opaque,
        true,
        [96, 160, 62],
        [118, 140, 76],
        [134, 97, 68],
        1.0,
        false,
    ),
    def(
        "Sand",
        RenderKind::Opaque,
        true,
        [220, 208, 164],
        [213, 200, 156],
        [204, 191, 148],
        1.0,
        false,
    ),
    def(
        "Gravel",
        RenderKind::Opaque,
        true,
        [133, 124, 122],
        [125, 117, 115],
        [116, 109, 107],
        1.0,
        false,
    ),
    def(
        "Oak Planks",
        RenderKind::Opaque,
        true,
        [182, 144, 94],
        [172, 135, 87],
        [158, 123, 78],
        1.0,
        false,
    ),
    def(
        "Oak Log",
        RenderKind::Opaque,
        true,
        [168, 136, 88],
        [104, 82, 52],
        [168, 136, 88],
        1.0,
        false,
    ),
    def(
        "Leaves",
        RenderKind::Opaque,
        true,
        [72, 126, 52],
        [62, 112, 45],
        [54, 98, 40],
        1.0,
        false,
    ),
    def(
        "Water",
        RenderKind::Transparent,
        false,
        [58, 124, 202],
        [48, 110, 190],
        [42, 98, 174],
        0.72,
        false,
    ),
    def(
        "Glass",
        RenderKind::Transparent,
        true,
        [210, 232, 240],
        [200, 222, 232],
        [190, 214, 226],
        0.32,
        false,
    ),
    def(
        "Snow",
        RenderKind::Opaque,
        true,
        [242, 247, 252],
        [232, 238, 246],
        [222, 230, 240],
        1.0,
        false,
    ),
    def(
        "Bedrock",
        RenderKind::Opaque,
        true,
        [46, 46, 50],
        [40, 40, 44],
        [34, 34, 38],
        1.0,
        false,
    ),
    def(
        "Coal Ore",
        RenderKind::Opaque,
        true,
        [104, 104, 108],
        [96, 96, 100],
        [88, 88, 92],
        1.0,
        false,
    ),
    def(
        "Iron Ore",
        RenderKind::Opaque,
        true,
        [156, 128, 108],
        [146, 120, 100],
        [136, 112, 94],
        1.0,
        false,
    ),
    def(
        "Gold Ore",
        RenderKind::Opaque,
        true,
        [198, 168, 78],
        [186, 156, 72],
        [172, 144, 66],
        1.0,
        false,
    ),
    def(
        "Diamond Ore",
        RenderKind::Opaque,
        true,
        [108, 206, 202],
        [98, 194, 190],
        [90, 180, 176],
        1.0,
        false,
    ),
    def(
        "Stone Bricks",
        RenderKind::Opaque,
        true,
        [154, 90, 76],
        [146, 84, 70],
        [136, 78, 65],
        1.0,
        false,
    ),
    def(
        "Lava",
        RenderKind::Transparent,
        false,
        [236, 116, 34],
        [226, 96, 26],
        [206, 78, 20],
        0.92,
        true,
    ),
    def(
        "Obsidian",
        RenderKind::Opaque,
        true,
        [44, 34, 60],
        [38, 30, 52],
        [32, 26, 44],
        1.0,
        false,
    ),
    def(
        "Sandstone",
        RenderKind::Opaque,
        true,
        [216, 202, 158],
        [208, 194, 150],
        [196, 182, 140],
        1.0,
        false,
    ),
    def(
        "Tall Grass",
        RenderKind::Cross,
        false,
        [104, 164, 66],
        [92, 150, 58],
        [80, 132, 50],
        1.0,
        false,
    ),
    def(
        "Flower",
        RenderKind::Cross,
        false,
        [208, 82, 128],
        [196, 72, 120],
        [120, 160, 70],
        1.0,
        false,
    ),
    def(
        "Torch",
        RenderKind::Cross,
        false,
        [232, 176, 84],
        [220, 160, 74],
        [180, 122, 62],
        1.0,
        true,
    ),
    def(
        "Mossy Cobblestone",
        RenderKind::Opaque,
        true,
        [104, 128, 92],
        [96, 118, 86],
        [88, 108, 78],
        1.0,
        false,
    ),
    def(
        "Cactus",
        RenderKind::Opaque,
        true,
        [82, 132, 62],
        [70, 118, 54],
        [58, 100, 46],
        1.0,
        false,
    ),
];

/// Number of layers in `assets/voxel_texture.png`.
///
/// Layer 0 is unused; layer `n` is the tile for the block whose texture index
/// is `n`. See `tools/gen_voxel_texture.py` for the strip generator.
pub const TILE_COUNT: u32 = 29;

/// Texture-array layer for a block's top, side and bottom faces.
///
/// Most blocks use one tile on every face. Grass and logs use the extra tiles
/// for their distinctive top/side faces.
#[inline]
pub fn texture_indices(id: BlockId) -> [u32; 3] {
    match id {
        GRASS => [4, 5, 3],
        LOG => [10, 9, 10],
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
        _ => 1,
    }
}

/// Average face color, used for hotbar swatches and UI.
#[inline]
pub fn face_color(id: BlockId) -> [u8; 3] {
    def_of(id).side
}

#[inline]
pub fn def_of(id: BlockId) -> &'static BlockDef {
    &BLOCKS[id as usize % BLOCK_COUNT]
}

// Small palette helpers. They are part of the block API used by the protocol
// bridge and UI, even when the current renderer happens not to call them.
#[allow(dead_code)]
#[inline]
pub fn kind_of(id: BlockId) -> RenderKind {
    def_of(id).kind
}

#[allow(dead_code)]
#[inline]
pub fn is_air(id: BlockId) -> bool {
    id == AIR
}

#[allow(dead_code)]
#[inline]
pub fn is_opaque(id: BlockId) -> bool {
    matches!(kind_of(id), RenderKind::Opaque)
}

#[inline]
pub fn is_solid(id: BlockId) -> bool {
    def_of(id).solid
}

/// Convert an 8-bit sRGB channel to a linear float.
#[allow(dead_code)]
#[inline]
pub fn srgb_to_linear(c: u8) -> f32 {
    let s = c as f32 / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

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
    match state >> 4 {
        0 => AIR,
        4 => STONE,          // index 1
        8 => COBBLESTONE,    // 2
        12 => DIRT,          // 3
        16 => GRASS,         // 4
        20 => SAND,          // 5
        24 => PLANKS,        // 6
        28 => LOG,           // 7
        32 => GLASS,         // 8
        40 => TORCH,         // 10
        192 => MOSSY_STONE,  // 48
        200 | 201 => PLANKS, // 50: Wooden Door bottom / top
        228 => SANDSTONE,    // 57
        340 => SNOW,         // 85
        388 => CACTUS,       // 97
        420 => BRICKS,       // 105
        824 => OBSIDIAN,     // 206
        850 => FLOWER,       // 212 sub 2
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
    let (material, variant): (u16, u16) = match id {
        STONE => (4, 0),
        COBBLESTONE => (8, 0),
        DIRT => (12, 0),
        GRASS => (16, 0),
        SAND => (20, 0),
        PLANKS => (24, 0),
        LOG => (28, 0),
        GLASS => (32, 0),
        TORCH => (40, 0),
        MOSSY_STONE => (192, 0),
        SANDSTONE => (228, 0),
        SNOW => (340, 0),
        CACTUS => (388, 0),
        BRICKS => (420, 0),
        OBSIDIAN => (824, 0),
        FLOWER => (850, 4),
        _ => (4, 0),
    };
    (material << 4) | variant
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

    #[test]
    fn pebble_state_round_trips_for_mapped_blocks() {
        assert_eq!(to_pebble_state(AIR), 0);
        for id in [
            STONE,
            COBBLESTONE,
            DIRT,
            GRASS,
            SAND,
            PLANKS,
            LOG,
            GLASS,
            TORCH,
            MOSSY_STONE,
            SANDSTONE,
            SNOW,
            CACTUS,
            BRICKS,
            OBSIDIAN,
            FLOWER,
        ] {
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
        assert_eq!(from_pebble_state(3200), PLANKS); // closed, var 0
        assert_eq!(from_pebble_state(3216), PLANKS); // top, var 0
        assert_eq!(from_pebble_state(3206), PLANKS); // open, var 6
        assert_eq!(from_pebble_state(3222), PLANKS); // top, open, var 6
        assert_eq!(from_pebble_state(3648), SANDSTONE);
        assert_eq!(from_pebble_state(5440), SNOW);
        assert_eq!(from_pebble_state(6208), CACTUS);
        assert_eq!(from_pebble_state(6720), BRICKS);
        assert_eq!(from_pebble_state(13184), OBSIDIAN);
        assert_eq!(from_pebble_state(13604), FLOWER);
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
        // Palette blocks with no wire id fall back to stone (visible both sides).
        for id in [
            GRAVEL,
            LEAVES,
            WATER,
            BEDROCK,
            COAL_ORE,
            IRON_ORE,
            GOLD_ORE,
            DIAMOND_ORE,
            LAVA,
            TALL_GRASS,
        ] {
            assert_eq!(
                to_pebble_state(id),
                64,
                "block {id} should fall back to stone"
            );
        }
    }
}
