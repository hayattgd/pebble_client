//! Local save/load for the client's block overlay.
//!
//! Pebble servers only persist edits, and the hall sends no terrain or
//! snapshot at all, so a rebuilt hall lives entirely in this client. This
//! module stores the local overlay — every cell the player placed or broke,
//! keyed by local coordinates — as a small JSON file under `saves/`.
//!
//! The file stores wire states (`(block << 6) | data`), not local palette ids,
//! so a save can be inspected with the same vocabulary as `terrain_data/` and
//! survives palette renumbering. Loading clears the world's current edits and
//! reapplies the file; the deterministic base terrain is generated as usual.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use bevy::prelude::{IVec3, Resource};
use bevy_voxel_world::prelude::{VoxelWorld, WorldVoxel};
use serde::{Deserialize, Serialize};

use crate::blocks::{self, BlockId};
use crate::world::MainWorld;

/// Root directory for local saves. Gitignored; created on first save.
pub const SAVE_DIR: &str = "saves";
const FORMAT_VERSION: u32 = 1;

/// Local overlay: the cells the player changed, in local (render) coordinates.
#[derive(Resource, Default)]
pub struct WorldEdits {
    blocks: BTreeMap<[i32; 3], BlockId>,
}

impl WorldEdits {
    pub fn record(&mut self, position: IVec3, block: BlockId) {
        self.blocks.insert(position.to_array(), block);
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
    }

    pub fn extend(&mut self, blocks: impl IntoIterator<Item = ([i32; 3], BlockId)>) {
        self.blocks.extend(blocks);
    }

    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[i32; 3], &BlockId)> {
        self.blocks.iter()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedWorld {
    version: u32,
    name: String,
    edits: Vec<SavedEdit>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedEdit {
    x: i32,
    y: i32,
    z: i32,
    state: u16,
}

/// A world name is a single path component: letters, digits, `-` and `_`.
pub fn sanitize_name(name: &str) -> Result<&str> {
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        bail!("world names use letters, digits, '-' and '_'");
    }
    Ok(name)
}

/// Path of `name`'s save file, after validating the name.
pub fn save_path(name: &str) -> Result<PathBuf> {
    Ok(Path::new(SAVE_DIR).join(format!("{}.json", sanitize_name(name)?)))
}

/// Write `edits` to `saves/<name>.json`, atomically replacing the old file.
pub fn save_world(name: &str, edits: &WorldEdits) -> Result<PathBuf> {
    let path = save_path(name)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }

    let mut saved = Vec::with_capacity(edits.len());
    for (position, block) in edits.iter() {
        saved.push(SavedEdit {
            x: position[0],
            y: position[1],
            z: position[2],
            state: blocks::to_pebble_state(*block),
        });
    }
    let world = SavedWorld {
        version: FORMAT_VERSION,
        name: name.to_owned(),
        edits: saved,
    };
    let text = serde_json::to_vec_pretty(&world).context("serialising world save")?;

    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &text).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("renaming to {}", path.display()))?;
    Ok(path)
}

/// Read `saves/<name>.json` back into local coordinates and palette blocks.
pub fn load_world(name: &str) -> Result<(PathBuf, Vec<([i32; 3], BlockId)>)> {
    let path = save_path(name)?;
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let world: SavedWorld =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    if world.version != FORMAT_VERSION {
        bail!(
            "{}: unsupported save version {} (expected {})",
            path.display(),
            world.version,
            FORMAT_VERSION
        );
    }

    let mut blocks = Vec::with_capacity(world.edits.len());
    for edit in world.edits {
        blocks.push((
            [edit.x, edit.y, edit.z],
            blocks::from_pebble_state(edit.state),
        ));
    }
    Ok((path, blocks))
}

/// Clear the world's current overlay and apply a saved one.
pub fn apply_world(
    world: &mut VoxelWorld<MainWorld>,
    edits: &mut WorldEdits,
    blocks: &[([i32; 3], BlockId)],
) {
    world.forget_edits();
    edits.clear();
    for (position, block) in blocks {
        let position = IVec3::from_array(*position);
        let voxel = if *block == blocks::AIR {
            WorldVoxel::Air
        } else {
            WorldVoxel::Solid(*block)
        };
        world.set_voxel(position, voxel);
        edits.record(position, *block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_name(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("selftest-{tag}-{}-{nanos}", std::process::id())
    }

    fn cleanup(name: &str) {
        if let Ok(path) = save_path(name) {
            let _ = fs::remove_file(&path);
        }
    }

    #[test]
    fn names_are_one_safe_path_component() {
        assert_eq!(sanitize_name("hall").unwrap(), "hall");
        assert_eq!(sanitize_name("hall_2-test").unwrap(), "hall_2-test");
        for bad in ["", "../hall", "a/b", "hall world", "hall.json"] {
            assert!(sanitize_name(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn save_round_trips_the_local_overlay() {
        let name = unique_name("roundtrip");
        let mut edits = WorldEdits::default();
        edits.record(IVec3::new(1, 2, 3), blocks::STONE);
        edits.record(IVec3::new(-4, 70, 9), blocks::MOSS_BLOCK);
        edits.record(IVec3::new(0, 0, 0), blocks::AIR);

        let path = save_world(&name, &edits).unwrap();
        assert!(path.ends_with(format!("{name}.json")));
        let (loaded_path, blocks) = load_world(&name).unwrap();
        assert_eq!(loaded_path, path);
        let map: BTreeMap<[i32; 3], BlockId> = blocks.into_iter().collect();
        assert_eq!(map.len(), 3);
        assert_eq!(map[&[1, 2, 3]], blocks::STONE);
        assert_eq!(map[&[-4, 70, 9]], blocks::MOSS_BLOCK);
        assert_eq!(map[&[0, 0, 0]], blocks::AIR);
        cleanup(&name);
    }

    #[test]
    fn missing_and_future_saves_are_errors() {
        let name = unique_name("missing");
        assert!(load_world(&name).is_err());

        let name = unique_name("version");
        let path = save_path(&name).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"version":99,"name":"x","edits":[]}"#).unwrap();
        let err = load_world(&name).unwrap_err().to_string();
        assert!(err.contains("unsupported save version"), "{err}");
        cleanup(&name);
    }
}
