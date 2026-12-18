//! Block palette and material metadata.
//!
//! Pebble's wire `state` packs a block id and a 6-bit data field:
//! `state = (block_id << 6) | data`, so `material = state >> 4` is
//! `4 × block_id + (data >> 4)` (see the "Block ids" section of PROTOCOL.md).
//! The ids below were verified against build 2026121207 by capturing the
//! official client placing known blocks through `tools/proxy.py` (2026-12-14);
//! the wider palette and the natural/building ids in `from_pebble_state` are
//! decoded from `pebble-re/docs/BLOCKS.md` (1207 reconstruction — accurate but
//! not capture-verified). The world generator keeps using this local palette;
//! `from_pebble_state` / `to_pebble_state` bridge it to the wire, falling back
//! to stone for blocks the wire has no known id for (diamond ore).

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
pub const DOOR: BlockId = 27;
pub const COPPER_ORE: BlockId = 28;
pub const CLAY: BlockId = 29;
pub const HARDENED_CLAY: BlockId = 30;
pub const MUD: BlockId = 31;
pub const ICE: BlockId = 32;
pub const SNOW_BLOCK: BlockId = 33;
pub const POLISHED_STONE: BlockId = 34;
pub const CLAY_BRICKS: BlockId = 35;
pub const SANDSTONE_BRICKS: BlockId = 36;
pub const MAPLE_PLANKS: BlockId = 37;
pub const REDWOOD_PLANKS: BlockId = 38;
pub const MANGROVE_PLANKS: BlockId = 39;
pub const MAPLE_LOG: BlockId = 40;
pub const REDWOOD_LOG: BlockId = 41;
pub const MANGROVE_LOG: BlockId = 42;
pub const MAPLE_LEAVES: BlockId = 43;
pub const PINE_LEAVES: BlockId = 44;
pub const REDWOOD_LEAVES: BlockId = 45;
pub const WOOL: BlockId = 46;
pub const RED_WOOL: BlockId = 47;
pub const BLUE_WOOL: BlockId = 48;
pub const YELLOW_WOOL: BlockId = 49;
pub const GREEN_WOOL: BlockId = 50;
pub const BASALT: BlockId = 51;
pub const CHALKSTONE: BlockId = 52;
pub const CINDERSTONE: BlockId = 53;
pub const BONE_BLOCK: BlockId = 54;
pub const SULFUR: BlockId = 55;
pub const MOSS_BLOCK: BlockId = 56;
pub const ASH_BLOCK: BlockId = 57;

pub const BLOCK_COUNT: usize = 58;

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

mod table;
mod texture;
mod wire;

pub use table::def_of;
pub use texture::{TILE_COUNT, texture_indices};
pub use wire::{from_pebble_state, to_pebble_state};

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

fn normalize_block_name(name: &str) -> String {
    name.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch == '_' || ch == '-' { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Look up a palette block by display name, ignoring case and treating
/// spaces/underscores/dashes as equivalent (`"oak_planks"` == `"Oak Planks"`).
/// `"air"` maps to [`AIR`], so `;set_block x y z air` clears a cell.
pub fn from_name(name: &str) -> Option<BlockId> {
    let needle = normalize_block_name(name);
    (0..BLOCK_COUNT as BlockId).find(|id| normalize_block_name(def_of(*id).name) == needle)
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
