//! Approximate Pebble terrain generator.
//!
//! Pebble regenerates its base world locally from `(seed, terrain)` and only
//! sends the edit overlay over the wire. The exact generator is not reversed
//! yet, so this module produces a deterministic, Pebble-flavoured approximation:
//! rolling hills, sandy coasts, snowy peaks, caves and scattered ores.
//!
//! The important property for the client is determinism: the same `(x, y, z)`
//! must always produce the same block, so chunks can be regenerated and later
//! patched with the server's exact edits.

use noise::{NoiseFn, Perlin};

use crate::blocks::{self, BlockId};

/// Sea level used by the approximation.
pub const SEA_LEVEL: i32 = 48;
/// Highest terrain elevation (inclusive).
pub const MAX_HEIGHT: i32 = 140;

/// A deterministic terrain sampler. Cheap to copy into meshing tasks.
#[derive(Clone, Copy, Debug)]
pub struct Terrain {
    seed: u32,
    noise: Perlin,
}

impl Terrain {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            noise: Perlin::new(seed),
        }
    }

    /// The seed this sampler was built from, shown in the UI later.
    #[allow(dead_code)]
    pub fn seed(self) -> u32 {
        self.seed
    }

    /// Terrain height at a world-space column.
    pub fn height(self, x: i32, z: i32) -> i32 {
        let x = x as f64;
        let z = z as f64;

        let continent = self.fbm(x * 0.0028, z * 0.0028, 4, 0.5);
        let hills = self.fbm(x * 0.011, z * 0.011, 4, 0.5);
        let detail = self.fbm(x * 0.047, z * 0.047, 2, 0.5);

        // Push the positive part of the continent noise into mountain ridges.
        let mountain = ((continent - 0.12) / 0.88).clamp(0.0, 1.0);
        let ridge = (1.0 - (continent.abs())).powi(2) * mountain;

        let height =
            SEA_LEVEL as f64 + continent * 34.0 + hills * 9.0 + detail * 2.0 + ridge * 38.0;

        (height as i32).clamp(1, MAX_HEIGHT)
    }

    /// Block at a world-space position. Used by tests, which sample without
    /// caching the column height.
    #[allow(dead_code)]
    pub fn voxel(self, x: i32, y: i32, z: i32) -> BlockId {
        self.voxel_with_height(x, y, z, self.height(x, z))
    }

    /// Block at a position whose column height is already known.
    pub fn voxel_with_height(self, x: i32, y: i32, z: i32, height: i32) -> BlockId {
        if y < 0 || y > MAX_HEIGHT + 8 {
            return blocks::AIR;
        }
        if y == 0 {
            return blocks::BEDROCK;
        }

        if y > height {
            if y <= SEA_LEVEL {
                return blocks::WATER;
            }
            if y == height + 1 {
                return self.surface_plant(x, z, height);
            }
            return blocks::AIR;
        }

        let depth = height - y;

        // Caves: carve tunnels out of the deeper rock. Keeping a roof of a few
        // blocks keeps the surface mostly intact.
        if depth > 5 && y > 2 {
            let cave = self
                .noise
                .get([x as f64 * 0.043, y as f64 * 0.063, z as f64 * 0.043]);
            let cave2 = self.noise.get([
                x as f64 * 0.017 + 41.0,
                y as f64 * 0.041 + 13.0,
                z as f64 * 0.017 - 29.0,
            ]);
            if cave > 0.48 || (cave2 > 0.56 && depth > 12) {
                return blocks::AIR;
            }
        }

        if depth == 0 {
            return self.surface_block(height, x, z);
        }

        if height <= SEA_LEVEL + 2 && depth <= 3 {
            if depth > 0 {
                // Mixed shore sediment under the top layer.
                match hash3(x, y, z, self.seed ^ 0x6D55_3B1F) % 13 {
                    0..=1 => return blocks::GRAVEL,
                    2 => return blocks::CLAY,
                    3 => return blocks::MUD,
                    _ => {}
                }
            }
            return blocks::SAND;
        }
        if height >= 79 && depth <= 2 {
            return blocks::SNOW_BLOCK;
        }
        if height >= 74 && depth <= 2 {
            return blocks::SNOW;
        }
        if depth <= 3 {
            return blocks::DIRT;
        }

        // Sparse ore pockets. The hash keeps ore placement stable across
        // regenerations just like the noise-based terrain.
        let ore = hash3(x, y, z, self.seed ^ 0x9E37_79B9) % 1000;
        let depth_bonus = (depth / 12).min(4) as u32;
        if ore < 5 + depth_bonus && y > 4 {
            return match ore % 4 {
                0 => blocks::COAL_ORE,
                1 => blocks::IRON_ORE,
                2 => blocks::GOLD_ORE,
                _ => blocks::DIAMOND_ORE,
            };
        }
        if depth > 18 && hash3(x, y, z, self.seed ^ 0x51ED_2701) % 233 == 0 {
            return blocks::MOSSY_STONE;
        }

        blocks::STONE
    }

    fn surface_block(self, height: i32, x: i32, z: i32) -> BlockId {
        if height <= SEA_LEVEL + 1 {
            return match hash3(x, 0, z, self.seed ^ 0x6D55_3B1F) % 16 {
                0..=1 => blocks::GRAVEL,
                2 => blocks::CLAY,
                3 => blocks::MUD,
                _ => blocks::SAND,
            };
        }
        if height >= 79 {
            // Packed snow blocks on the summit, snow layers just below.
            blocks::SNOW_BLOCK
        } else if height >= 74 {
            blocks::SNOW
        } else if hash3(x, 0, z, self.seed ^ 0xA53C_9E17) % 37 == 0 {
            blocks::MOSSY_STONE
        } else {
            blocks::GRASS
        }
    }

    fn surface_plant(self, x: i32, z: i32, height: i32) -> BlockId {
        if height <= SEA_LEVEL + 1 || height >= 72 {
            return blocks::AIR;
        }
        // Do not put plants on a cave roof or a stone peak.
        let surface = self.surface_block(height, x, z);
        if surface != blocks::GRASS {
            return blocks::AIR;
        }
        match hash3(x, height, z, self.seed ^ 0xC2B2_AE35) % 100 {
            0..=4 => blocks::TALL_GRASS,
            5..=6 => blocks::FLOWER,
            7 => blocks::TORCH,
            _ => blocks::AIR,
        }
    }

    /// Fractal Perlin noise normalised to roughly `-1..=1`.
    fn fbm(self, x: f64, z: f64, octaves: u32, persistence: f64) -> f64 {
        let mut frequency = 1.0;
        let mut amplitude = 1.0;
        let mut sum = 0.0;
        let mut norm = 0.0;
        for _ in 0..octaves {
            sum += self.noise.get([x * frequency, z * frequency]) * amplitude;
            norm += amplitude;
            amplitude *= persistence;
            frequency *= 2.0;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }

    /// Find a dry spawn point near the origin.
    pub fn spawn_position(self) -> bevy::math::Vec3 {
        for radius in 0..64 {
            for (x, z) in ring(radius) {
                let height = self.height(x, z);
                if height > SEA_LEVEL + 2 && height < 72 {
                    return bevy::math::Vec3::new(
                        x as f32 + 0.5,
                        height as f32 + 2.0,
                        z as f32 + 0.5,
                    );
                }
            }
        }
        bevy::math::Vec3::new(0.5, SEA_LEVEL as f32 + 8.0, 0.5)
    }
}

impl Default for Terrain {
    fn default() -> Self {
        Self::new(0)
    }
}

fn ring(radius: i32) -> impl Iterator<Item = (i32, i32)> {
    let mut points = Vec::new();
    if radius == 0 {
        points.push((0, 0));
        return points.into_iter();
    }
    for x in -radius..=radius {
        for z in -radius..=radius {
            if x.abs() == radius || z.abs() == radius {
                points.push((x, z));
            }
        }
    }
    points.into_iter()
}

#[inline]
fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = seed ^ 0x811C_9DC5;
    for v in [x as u32, y as u32, z as u32] {
        h ^= v;
        h = h.wrapping_mul(0x0100_0193);
        h ^= h >> 15;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_is_deterministic() {
        let a = Terrain::new(42);
        let b = Terrain::new(42);
        for x in -8..=8 {
            for z in -8..=8 {
                assert_eq!(a.height(x, z), b.height(x, z));
                for y in 0..=MAX_HEIGHT {
                    assert_eq!(a.voxel(x, y, z), b.voxel(x, y, z));
                }
            }
        }
    }

    #[test]
    fn different_seeds_differ() {
        let a = Terrain::new(1);
        let b = Terrain::new(2);
        let mut differences = 0;
        for x in -20..=20 {
            for z in -20..=20 {
                if a.height(x, z) != b.height(x, z) {
                    differences += 1;
                }
            }
        }
        assert!(
            differences > 100,
            "seeds produced only {differences} different columns"
        );
    }

    #[test]
    fn new_palette_blocks_appear_in_the_world() {
        let terrain = Terrain::new(0);
        let mut shoreline = 0;
        let mut peaks = 0;
        let mut max_height = 0;
        for x in -256..=256 {
            for z in -256..=256 {
                let height = terrain.height(x, z);
                max_height = max_height.max(height);
                let surface = terrain.voxel(x, height, z);
                if matches!(surface, blocks::GRAVEL | blocks::CLAY | blocks::MUD) {
                    shoreline += 1;
                }
                if surface == blocks::SNOW_BLOCK {
                    peaks += 1;
                }
            }
        }
        assert!(
            shoreline > 20,
            "only {shoreline} mixed-sediment shore blocks"
        );
        assert!(peaks > 0, "no packed-snow peaks (max height {max_height})");
    }

    #[test]
    fn spawn_is_above_sea_level() {
        for seed in 0..8 {
            let spawn = Terrain::new(seed).spawn_position();
            assert!(spawn.y > SEA_LEVEL as f32, "seed {seed} spawned in water");
        }
    }
}
