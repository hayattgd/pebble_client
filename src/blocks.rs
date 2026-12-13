//! Block palette and material metadata.
//!
//! Pebble's wire `state` value is `material << 4 | variant` (see docs/ITEMS.md).
//! The exact numeric material ids are only partially reversed, so the world
//! generator uses this local palette and `from_pebble_state` provides a
//! best-effort bridge for protocol integration later.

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
        "Planks",
        RenderKind::Opaque,
        true,
        [182, 144, 94],
        [172, 135, 87],
        [158, 123, 78],
        1.0,
        false,
    ),
    def(
        "Log",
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
        "Bricks",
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
        "Mossy Stone",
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

/// Best-effort bridge from a wire `state` to a local block id.
///
/// `state == 0` is air. Known material ids observed in captures:
/// 200 = dirt, 201 = grass. Everything else falls back based on height-free
/// heuristics until the material registry is fully reversed.
#[allow(dead_code)]
pub fn from_pebble_state(state: u16) -> BlockId {
    if state == 0 {
        return AIR;
    }
    let material = state >> 4;
    let variant = (state & 0xF) as u8;
    match material {
        0 => AIR,
        200 => DIRT,
        201 => GRASS,
        202 => SAND,
        203 => STONE,
        204 => COBBLESTONE,
        205 => PLANKS,
        206 => LOG,
        207 => LEAVES,
        208 => WATER,
        209 => GLASS,
        210 => SNOW,
        211 => BRICKS,
        212 => OBSIDIAN,
        213 => GRAVEL,
        214 => SANDSTONE,
        _ => {
            // Unmapped material: keep a stable, non-air block so edits remain visible.
            let _ = variant;
            STONE
        }
    }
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
