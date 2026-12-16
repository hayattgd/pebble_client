use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use bevy_voxel_world::custom_meshing::CHUNK_SIZE_F;
use bevy_voxel_world::prelude::*;

use crate::blocks;
use crate::chat::Chat;
use crate::terrain::{MAX_HEIGHT, Terrain};
use crate::world_save::{self, WorldEdits};

#[derive(Resource, Clone)]
pub(crate) struct MainWorld {
    pub(crate) terrain: Terrain,
}

impl Default for MainWorld {
    fn default() -> Self {
        Self {
            terrain: Terrain::default(),
        }
    }
}

impl VoxelWorldConfig for MainWorld {
    type MaterialIndex = u8;
    type ChunkUserBundle = ();

    fn spawning_distance(&self) -> u32 {
        9
    }

    fn min_despawn_distance(&self) -> u32 {
        2
    }

    fn voxel_texture(&self) -> Option<(String, u32)> {
        Some(("voxel_texture.png".to_string(), blocks::TILE_COUNT))
    }

    fn texture_index_mapper(&self) -> TextureIndexMapperFn<Self::MaterialIndex> {
        Arc::new(blocks::texture_indices)
    }

    fn voxel_lookup_delegate(&self) -> VoxelLookupDelegate<Self::MaterialIndex> {
        let terrain = self.terrain;
        Box::new(move |_chunk_pos, _lod, _previous| {
            // A chunk asks for its padded cube in arbitrary order. Caching the
            // column height keeps two noise evaluations per column instead of
            // two per voxel.
            let mut heights: HashMap<(i32, i32), i32> = HashMap::new();
            Box::new(move |position, _previous| {
                if position.y < 0 || position.y > MAX_HEIGHT + 8 {
                    return WorldVoxel::Air;
                }
                let key = (position.x, position.z);
                let height = *heights
                    .entry(key)
                    .or_insert_with(|| terrain.height(position.x, position.z));
                let block = terrain.voxel_with_height(position.x, position.y, position.z, height);
                if block == blocks::AIR {
                    WorldVoxel::Air
                } else {
                    WorldVoxel::Solid(block)
                }
            })
        })
    }

    fn translucent_materials(&self) -> Vec<(Self::MaterialIndex, Translucency)> {
        vec![
            (blocks::WATER, Translucency::blended()),
            (blocks::GLASS, Translucency::blended()),
            (blocks::LAVA, Translucency::blended()),
            (blocks::LEAVES, Translucency::cutout()),
            (blocks::TALL_GRASS, Translucency::cutout()),
            (blocks::FLOWER, Translucency::cutout()),
            (blocks::TORCH, Translucency::cutout()),
        ]
    }

    fn chunk_lod(
        &self,
        chunk_position: IVec3,
        _previous_lod: Option<LodLevel>,
        camera_position: Vec3,
    ) -> LodLevel {
        let center_x = chunk_position.x as f32 * CHUNK_SIZE_F + CHUNK_SIZE_F * 0.5;
        let center_z = chunk_position.z as f32 * CHUNK_SIZE_F + CHUNK_SIZE_F * 0.5;
        let distance =
            Vec2::new(center_x - camera_position.x, center_z - camera_position.z).length();
        if distance > 230.0 {
            2
        } else if distance > 130.0 {
            1
        } else {
            0
        }
    }
}

/// Seed the world was generated from (`;seed`).
#[derive(Resource)]
pub(crate) struct WorldSeed(pub(crate) u32);

/// Local save settings: the name `;save` uses by default (the realm name) and
/// the explicit `--world NAME` that is loaded at startup and saved on exit.
#[derive(Resource, Clone)]
pub(crate) struct WorldSaveConfig {
    pub(crate) default_name: String,
    pub(crate) autosave: Option<String>,
}

/// One-shot startup load requested by `--world NAME`.
#[derive(Resource)]
pub(crate) struct PendingWorldLoad(pub(crate) Option<String>);

// ---------------------------------------------------------------------------
// Local world saves (the hall sends no terrain or snapshot, so a rebuilt hall
// lives entirely in this client's overlay; see `world_save.rs`).
// ---------------------------------------------------------------------------

/// Load `--world NAME` once, before `net_sync` applies server edits.
pub(crate) fn apply_pending_world_load(
    mut pending: ResMut<PendingWorldLoad>,
    mut world: VoxelWorld<MainWorld>,
    mut edits: ResMut<WorldEdits>,
    mut chat: ResMut<Chat>,
) {
    let Some(name) = pending.0.take() else {
        return;
    };
    match world_save::load_world(&name) {
        Ok((path, blocks)) => {
            let count = blocks.len();
            world_save::apply_world(&mut world, &mut edits, &blocks);
            let message = format!("loaded {count} edits from {}", path.display());
            println!("pebble_client: {message}");
            chat.push_system(message);
        }
        Err(err) => {
            let message = format!("no saved world '{name}' yet ({err:#})");
            println!("pebble_client: {message}");
            chat.push_system(message);
        }
    }
}

/// Save `--world NAME` when the app exits through Bevy (window close, `/quit`).
pub(crate) fn autosave_world(
    config: Res<WorldSaveConfig>,
    edits: Res<WorldEdits>,
    mut exit: MessageReader<AppExit>,
) {
    if exit.read().next().is_none() {
        return;
    }
    let Some(name) = &config.autosave else {
        return;
    };
    match world_save::save_world(name, &edits) {
        Ok(path) => println!(
            "pebble_client: saved {} edits to {}",
            edits.len(),
            path.display()
        ),
        Err(err) => eprintln!("pebble_client: autosave failed: {err:#}"),
    }
}

/// Apply a wire `state` to the voxel world through the local block bridge.
pub(crate) fn apply_wire_state(world: &mut VoxelWorld<MainWorld>, position: [i32; 3], state: u16) {
    let block = blocks::from_pebble_state(state);
    let voxel = if block == blocks::AIR {
        WorldVoxel::Air
    } else {
        WorldVoxel::Solid(block)
    };
    world.set_voxel(IVec3::new(position[0], position[1], position[2]), voxel);
}
