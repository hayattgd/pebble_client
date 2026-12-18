//! Client-local survival mode: health, damage and a block-count inventory.
//!
//! Pebble's wire protocol carries no health/hunger packets: the official
//! client's survival/creative switch is a local game-mode injection, and the
//! save profile's `health`/`mana` only travel inside `progress` (which this
//! client never uploads — see AGENTS.md). Everything here is therefore local
//! state, selected with `--survival` / `;survival` / `;creative` and reset when
//! the client exits.
//!
//! Mechanics:
//! - 20 HP (10 hearts) with fall damage (1 HP per block past 3), lava damage
//!   (4 HP/s), drowning (10 s of breath, then 2 HP/s) and slow regeneration
//!   after 8 s without damage.
//! - Breaking a block adds it to the local inventory; placing consumes one.
//!   Creative mode ignores the counts and never takes damage.
//! - At 0 HP the player dies and must respawn (`R` or `;kill`).

use bevy::prelude::*;
use bevy_voxel_world::prelude::*;

use crate::blocks::{self, BlockId};
use crate::chat::Chat;
use crate::player::Player;
use crate::world::MainWorld;

pub(crate) const MAX_HEALTH: f32 = 20.0;
/// Seconds of breath while the eyes are underwater.
pub(crate) const BREATH_SECONDS: f32 = 10.0;
/// Health lost per second while submerged with no breath left.
const DROWN_DAMAGE: f32 = 2.0;
/// Health lost per second while standing in lava.
const LAVA_DAMAGE: f32 = 4.0;
/// Seconds without damage before health starts regenerating.
const REGEN_DELAY: f32 = 8.0;
/// Health per second once regeneration starts.
const REGEN_RATE: f32 = 0.5;
/// Fall distance (blocks) before damage starts.
const SAFE_FALL: f32 = 3.0;
/// Breath recovered per second out of water.
const BREATH_RECOVERY: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GameMode {
    #[default]
    Creative,
    Survival,
}

impl GameMode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            GameMode::Creative => "creative",
            GameMode::Survival => "survival",
        }
    }
}

#[derive(Resource)]
pub(crate) struct Survival {
    pub(crate) mode: GameMode,
    pub(crate) health: f32,
    pub(crate) dead: bool,
    /// Local survival block counts per palette id (the hotbar shows them).
    pub(crate) counts: [u32; blocks::BLOCK_COUNT],
    /// Blocks fallen since leaving the ground (fall damage).
    pub(crate) fall_distance: f32,
    /// Seconds of breath left while submerged.
    pub(crate) breath: f32,
    /// Seconds since the last damage tick (regeneration).
    pub(crate) since_damage: f32,
}

impl Default for Survival {
    fn default() -> Self {
        Self::new(GameMode::Creative)
    }
}

impl Survival {
    /// A survival state in `mode`. The starter kit only matters in survival.
    pub(crate) fn new(mode: GameMode) -> Self {
        let mut counts = [0u32; blocks::BLOCK_COUNT];
        counts[blocks::DIRT as usize] = 16;
        counts[blocks::STONE as usize] = 16;
        counts[blocks::PLANKS as usize] = 8;
        Self {
            mode,
            health: MAX_HEALTH,
            dead: false,
            counts,
            fall_distance: 0.0,
            breath: BREATH_SECONDS,
            since_damage: 0.0,
        }
    }

    pub(crate) fn count(&self, block: BlockId) -> u32 {
        self.counts[block as usize % blocks::BLOCK_COUNT]
    }

    pub(crate) fn add(&mut self, block: BlockId, amount: u32) {
        if block == blocks::AIR {
            return;
        }
        let slot = &mut self.counts[block as usize % blocks::BLOCK_COUNT];
        *slot = slot.saturating_add(amount);
    }

    /// Consume one block for placement; `false` when the survival inventory
    /// has none left.
    pub(crate) fn take(&mut self, block: BlockId) -> bool {
        if block == blocks::AIR {
            return false;
        }
        let slot = &mut self.counts[block as usize % blocks::BLOCK_COUNT];
        if *slot == 0 {
            return false;
        }
        *slot -= 1;
        true
    }

    /// Switch modes, restoring full health and clearing the death state.
    pub(crate) fn set_mode(&mut self, mode: GameMode) {
        self.mode = mode;
        self.dead = false;
        self.health = MAX_HEALTH;
        self.fall_distance = 0.0;
        self.breath = BREATH_SECONDS;
        self.since_damage = 0.0;
    }

    /// Apply damage in survival; returns `true` when this blow was fatal.
    pub(crate) fn damage(&mut self, amount: f32) -> bool {
        if self.mode != GameMode::Survival || self.dead || amount <= 0.0 {
            return false;
        }
        self.since_damage = 0.0;
        self.health = (self.health - amount).max(0.0);
        if self.health <= 0.0 {
            self.dead = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn respawn(&mut self) {
        self.health = MAX_HEALTH;
        self.dead = false;
        self.fall_distance = 0.0;
        self.breath = BREATH_SECONDS;
        self.since_damage = 0.0;
    }
}

fn block_at(world: &VoxelWorld<MainWorld>, position: IVec3) -> BlockId {
    match world.get_voxel(position) {
        WorldVoxel::Solid(block) => block,
        _ => blocks::AIR,
    }
}

/// Health, fall damage, lava/drowning damage and regeneration.
///
/// Runs right after [`crate::player::update_player`] so the landing state and
/// velocity it just computed are the ones used here.
pub(crate) fn survival_update(
    time: Res<Time>,
    player: Res<Player>,
    world: VoxelWorld<MainWorld>,
    mut survival: ResMut<Survival>,
    mut chat: ResMut<Chat>,
    mut was_on_ground: Local<bool>,
) {
    if survival.mode != GameMode::Survival {
        survival.fall_distance = 0.0;
        *was_on_ground = player.on_ground;
        return;
    }
    if survival.dead {
        *was_on_ground = player.on_ground;
        return;
    }

    let dt = time.delta_secs().min(0.05);

    // Fall damage: accumulate while falling (not flying) and apply on landing.
    if player.fly {
        survival.fall_distance = 0.0;
    } else if player.on_ground {
        if !*was_on_ground && survival.fall_distance > SAFE_FALL {
            let damage = (survival.fall_distance - SAFE_FALL).floor();
            if survival.damage(damage) {
                chat.push_system("You died. Press R (or ;kill) to respawn.");
                *was_on_ground = player.on_ground;
                return;
            }
        }
        survival.fall_distance = 0.0;
    } else {
        survival.fall_distance += (-player.velocity.y).max(0.0) * dt;
    }
    *was_on_ground = player.on_ground;

    // Lava and drowning use the feet/eye cells in the local voxel world.
    let feet = player.position;
    let feet_cell = IVec3::new(
        feet.x.floor() as i32,
        feet.y.floor() as i32,
        feet.z.floor() as i32,
    );
    let eye = player.eye();
    let eye_cell = IVec3::new(
        eye.x.floor() as i32,
        eye.y.floor() as i32,
        eye.z.floor() as i32,
    );
    let in_lava =
        block_at(&world, feet_cell) == blocks::LAVA || block_at(&world, eye_cell) == blocks::LAVA;
    if in_lava && survival.damage(LAVA_DAMAGE * dt) {
        chat.push_system("You died. Press R (or ;kill) to respawn.");
        return;
    }
    if block_at(&world, eye_cell) == blocks::WATER {
        survival.breath = (survival.breath - dt).max(0.0);
        if survival.breath <= 0.0 && survival.damage(DROWN_DAMAGE * dt) {
            chat.push_system("You died. Press R (or ;kill) to respawn.");
            return;
        }
    } else {
        survival.breath = (survival.breath + dt * BREATH_RECOVERY).min(BREATH_SECONDS);
    }

    // Slow regeneration once out of combat.
    survival.since_damage += dt;
    if survival.since_damage >= REGEN_DELAY {
        survival.health = (survival.health + REGEN_RATE * dt).min(MAX_HEALTH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_add_and_take() {
        let mut survival = Survival::new(GameMode::Survival);
        assert_eq!(survival.count(blocks::DIRT), 16);
        assert!(survival.take(blocks::DIRT));
        assert_eq!(survival.count(blocks::DIRT), 15);
        survival.add(blocks::DIRT, 3);
        assert_eq!(survival.count(blocks::DIRT), 18);

        assert_eq!(survival.count(blocks::GLASS), 0);
        assert!(!survival.take(blocks::GLASS));
        survival.add(blocks::AIR, 5);
        assert_eq!(survival.count(blocks::AIR), 0);
        assert!(!survival.take(blocks::AIR));
    }

    #[test]
    fn survival_takes_damage_and_dies() {
        let mut survival = Survival::new(GameMode::Survival);
        assert!(!survival.damage(5.0));
        assert_eq!(survival.health, 15.0);
        assert!(!survival.dead);
        assert!(survival.damage(15.0));
        assert_eq!(survival.health, 0.0);
        assert!(survival.dead);
        // No further damage once dead.
        assert!(!survival.damage(5.0));
        survival.respawn();
        assert_eq!(survival.health, MAX_HEALTH);
        assert!(!survival.dead);
    }

    #[test]
    fn creative_never_takes_damage() {
        let mut survival = Survival::new(GameMode::Creative);
        assert!(!survival.damage(100.0));
        assert_eq!(survival.health, MAX_HEALTH);
        assert!(!survival.dead);
    }

    #[test]
    fn switching_modes_resets_state() {
        let mut survival = Survival::new(GameMode::Survival);
        survival.damage(19.0);
        assert!(survival.health < MAX_HEALTH);
        survival.set_mode(GameMode::Creative);
        assert_eq!(survival.mode, GameMode::Creative);
        assert_eq!(survival.health, MAX_HEALTH);
        assert!(!survival.dead);
        survival.set_mode(GameMode::Survival);
        assert_eq!(survival.mode, GameMode::Survival);
    }
}
