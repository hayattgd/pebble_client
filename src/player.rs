use bevy::input::mouse::{AccumulatedMouseMotion, MouseWheel};
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy_voxel_world::prelude::*;

use crate::blocks::{self, BlockId};
use crate::chat::Chat;
use crate::network::NetCommand;
use crate::pose::Pose;
use crate::session::{Net, NetStatus};
use crate::survival::{GameMode, Survival};
use crate::terrain::MAX_HEIGHT;
use crate::ui::inventory::InventoryView;
use crate::ui::popup::PopupUi;
use crate::world::MainWorld;
use crate::world_save::WorldEdits;

pub(crate) const PLAYER_RADIUS: f32 = 0.3;
pub(crate) const PLAYER_HEIGHT: f32 = 1.8;
pub(crate) const WALK_SPEED: f32 = 5.6;
pub(crate) const SPRINT_SPEED: f32 = 9.2;
pub(crate) const FLY_SPEED: f32 = 16.0;
pub(crate) const FLY_SPRINT_SPEED: f32 = 34.0;
pub(crate) const GRAVITY: f32 = 26.0;
pub(crate) const JUMP_SPEED: f32 = 8.6;
pub(crate) const MOUSE_SENSITIVITY: f32 = 0.0022;

/// Cycle a hotbar slot through the whole palette, skipping air.
pub(crate) fn cycle_palette_block(current: BlockId, forward: bool) -> BlockId {
    let count = blocks::BLOCK_COUNT as BlockId;
    let mut id = current % count;
    loop {
        id = if forward {
            (id + 1) % count
        } else {
            (id + count - 1) % count
        };
        if id != blocks::AIR {
            return id;
        }
    }
}

pub(crate) const HOTBAR_DEFAULT: [BlockId; 9] = [
    blocks::GRASS,
    blocks::DIRT,
    blocks::STONE,
    blocks::COBBLESTONE,
    blocks::PLANKS,
    blocks::LOG,
    blocks::LEAVES,
    blocks::SAND,
    blocks::GLASS,
];

#[derive(Resource)]
pub(crate) struct Player {
    pub(crate) position: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) fly: bool,
    pub(crate) on_ground: bool,
    pub(crate) spawn: Vec3,
    /// Current pose; packed into every outgoing `pose_motion` (see
    /// [`crate::pose`]).
    pub(crate) pose: Pose,
}

impl Player {
    pub(crate) fn new(spawn: Vec3) -> Self {
        Self {
            position: spawn,
            velocity: Vec3::ZERO,
            yaw: 0.35,
            pitch: -0.15,
            fly: true,
            on_ground: false,
            spawn,
            pose: Pose::Stand,
        }
    }

    pub(crate) fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * self.pose.eye_height()
    }

    pub(crate) fn body_height(&self) -> f32 {
        self.pose.body_height()
    }

    pub(crate) fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }
}

#[derive(Resource)]
pub(crate) struct ClientState {
    pub(crate) selected: usize,
    pub(crate) hotbar: [BlockId; 9],
    pub(crate) show_debug: bool,
    pub(crate) locked: bool,
    pub(crate) ignore_click: bool,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            selected: 0,
            hotbar: HOTBAR_DEFAULT,
            show_debug: true,
            locked: true,
            ignore_click: false,
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct TargetBlock(pub(crate) Option<IVec3>);

#[derive(Component)]
pub(crate) struct CameraMarker;
#[derive(Component)]
pub(crate) struct OutlineSegment(pub(crate) u8);
pub(crate) fn update_player(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    world: VoxelWorld<MainWorld>,
    mut player: ResMut<Player>,
    state: Res<ClientState>,
    chat: Res<Chat>,
    popup: Res<PopupUi>,
    mut survival: ResMut<Survival>,
    mut camera: Query<&mut Transform, With<CameraMarker>>,
) {
    // Typing or being dead freezes the player and the camera.
    if chat.open || popup.is_open() || survival.dead {
        return;
    }

    let dt = time.delta_secs().min(0.05);

    if state.locked {
        player.yaw -= motion.delta.x * MOUSE_SENSITIVITY;
        player.pitch = (player.pitch - motion.delta.y * MOUSE_SENSITIVITY).clamp(-1.53, 1.53);
    }

    if keys.just_pressed(KeyCode::KeyF) {
        player.fly = !player.fly;
        player.velocity = Vec3::ZERO;
    }
    if keys.just_pressed(KeyCode::KeyR) {
        survival.respawn();
        player.position = player.spawn;
        player.velocity = Vec3::ZERO;
        player.on_ground = false;
        player.pose = Pose::Stand;
    }

    // Pose shortcuts mirror the reference client (Z sit, X swim, G crawl,
    // K ride); `;pose` in chat sets the same state. Space stands back up.
    if keys.just_pressed(KeyCode::KeyZ) {
        player.pose = if player.pose == Pose::Sit {
            Pose::Stand
        } else {
            Pose::Sit
        };
        player.velocity = Vec3::ZERO;
    }
    if keys.just_pressed(KeyCode::KeyX) {
        player.pose = if player.pose == Pose::Swim {
            Pose::Stand
        } else {
            Pose::Swim
        };
    }
    if keys.just_pressed(KeyCode::KeyG) {
        player.pose = if player.pose == Pose::Crawl {
            Pose::Stand
        } else {
            Pose::Crawl
        };
    }
    if keys.just_pressed(KeyCode::KeyK) {
        player.pose = if player.pose == Pose::Ride {
            Pose::Stand
        } else {
            Pose::Ride
        };
        player.velocity = Vec3::ZERO;
    }
    if player.pose.is_seated() && keys.just_pressed(KeyCode::Space) {
        player.pose = Pose::Stand;
    }

    let forward = Vec3::new(-player.yaw.sin(), 0.0, -player.yaw.cos());
    let right = Vec3::new(player.yaw.cos(), 0.0, -player.yaw.sin());

    let mut input = Vec3::ZERO;
    if keys.pressed(KeyCode::KeyW) {
        input += forward;
    }
    if keys.pressed(KeyCode::KeyS) {
        input -= forward;
    }
    if keys.pressed(KeyCode::KeyD) {
        input += right;
    }
    if keys.pressed(KeyCode::KeyA) {
        input -= right;
    }
    if input.length_squared() > 0.0 {
        input = input.normalize();
    }

    let sprinting = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    if player.fly {
        let speed = if sprinting {
            FLY_SPRINT_SPEED
        } else {
            FLY_SPEED
        };
        let vertical = if keys.pressed(KeyCode::Space) {
            1.0
        } else if keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight) {
            -1.0
        } else {
            0.0
        };
        // Sitting/riding pins horizontal movement even in fly mode.
        let walk = if player.pose.is_seated() {
            Vec3::ZERO
        } else {
            input
        };
        player.velocity = walk * speed * player.pose.speed_scale() + Vec3::Y * vertical * speed;
    } else {
        let speed = if sprinting { SPRINT_SPEED } else { WALK_SPEED };
        let walk = (if player.pose.is_seated() {
            Vec3::ZERO
        } else {
            input
        }) * player.pose.speed_scale();
        player.velocity.x = walk.x * speed;
        player.velocity.z = walk.z * speed;

        if player.pose == Pose::Swim {
            // Swimming is the one pose with a wire bit; it also gets buoyant
            // local movement so the pose is not purely cosmetic.
            player.velocity.y -= GRAVITY * 0.25 * dt;
            if keys.pressed(KeyCode::Space) {
                player.velocity.y = 4.5;
                player.on_ground = false;
            } else if keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight) {
                player.velocity.y = -3.0;
            }
        } else {
            player.velocity.y -= GRAVITY * dt;
        }

        if player.on_ground && keys.just_pressed(KeyCode::Space) && !player.pose.is_seated() {
            player.velocity.y = JUMP_SPEED;
            player.on_ground = false;
        }
    }

    let body_height = player.body_height();
    let mut next = player.position;
    next.x += player.velocity.x * dt;
    if collides(&world, next, body_height) {
        next.x = player.position.x;
        player.velocity.x = 0.0;
    }

    next.z += player.velocity.z * dt;
    if collides(&world, next, body_height) {
        next.z = player.position.z;
        player.velocity.z = 0.0;
    }

    next.y += player.velocity.y * dt;
    if collides(&world, next, body_height) {
        if player.velocity.y < 0.0 {
            player.on_ground = true;
        }
        next.y = player.position.y;
        player.velocity.y = 0.0;
    } else {
        player.on_ground = false;
    }

    player.position = next;
    if player.position.y < -20.0 {
        player.position = player.spawn;
        player.velocity = Vec3::ZERO;
    }

    if let Ok(mut transform) = camera.single_mut() {
        transform.translation = player.eye();
        transform.rotation = player.rotation();
    }
}

pub(crate) fn collides(world: &VoxelWorld<'_, '_, MainWorld>, feet: Vec3, height: f32) -> bool {
    let min_x = (feet.x - PLAYER_RADIUS).floor() as i32;
    let max_x = (feet.x + PLAYER_RADIUS).floor() as i32;
    let min_y = feet.y.floor() as i32;
    let max_y = (feet.y + height).floor() as i32;
    let min_z = (feet.z - PLAYER_RADIUS).floor() as i32;
    let max_z = (feet.z + PLAYER_RADIUS).floor() as i32;

    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                if let WorldVoxel::Solid(block) = world.get_voxel(IVec3::new(x, y, z)) {
                    if blocks::is_solid(block) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub(crate) fn target_and_interact(
    mouse: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<ClientState>,
    player: Res<Player>,
    camera: Query<&Transform, With<CameraMarker>>,
    mut target: ResMut<TargetBlock>,
    mut world: VoxelWorld<MainWorld>,
    net: Res<Net>,
    status: Res<NetStatus>,
    mut chat: ResMut<Chat>,
    popup: Res<PopupUi>,
    mut survival: ResMut<Survival>,
    mut edits: ResMut<WorldEdits>,
) {
    // Clicks while typing (or after dying) are not edits.
    if chat.open || popup.is_open() || survival.dead {
        target.0 = None;
        return;
    }

    let Ok(transform) = camera.single() else {
        return;
    };

    if !state.locked {
        target.0 = None;
        return;
    }

    let ray = Ray3d::new(transform.translation, transform.forward());
    let hit = world.raycast(ray, &|(_, voxel)| match voxel {
        WorldVoxel::Solid(block) => blocks::is_solid(block),
        _ => false,
    });

    target.0 = hit.as_ref().map(|hit| hit.voxel_pos());

    if state.ignore_click {
        state.ignore_click = false;
        return;
    }

    if mouse.just_pressed(MouseButton::Left) {
        let Some(hit) = hit.as_ref() else {
            return;
        };
        let position = hit.voxel_pos();
        if let WorldVoxel::Solid(block) = world.get_voxel(position) {
            if block != blocks::BEDROCK {
                world.set_voxel(position, WorldVoxel::Air);
                edits.record(position, blocks::AIR);
                if survival.mode == GameMode::Survival {
                    survival.add(block, 1);
                }
                if status.editable {
                    if let Some(handle) = &net.0 {
                        handle.send(NetCommand::Edit {
                            position: position.to_array(),
                            state: 0,
                        });
                    }
                }
            }
        }
    }

    if mouse.just_pressed(MouseButton::Right) {
        let Some(hit) = hit.as_ref() else {
            return;
        };
        let normal = hit.voxel_normal().unwrap_or(IVec3::Y);
        let position = hit.voxel_pos() + normal;
        if position.y < 1 || position.y > MAX_HEIGHT + 4 {
            return;
        }
        if player_intersects_block(position, player.position, player.body_height()) {
            return;
        }
        if matches!(
            world.get_voxel(position),
            WorldVoxel::Air | WorldVoxel::Unset
        ) {
            let block = state.hotbar[state.selected];
            if survival.mode == GameMode::Survival && !survival.take(block) {
                chat.push_system(format!("out of {}", blocks::def_of(block).name));
                return;
            }
            world.set_voxel(position, WorldVoxel::Solid(block));
            edits.record(position, block);
            if status.editable {
                if let Some(handle) = &net.0 {
                    handle.send(NetCommand::Edit {
                        position: position.to_array(),
                        state: blocks::to_pebble_state(block),
                    });
                }
            }
        }
    }
}

pub(crate) fn player_intersects_block(block: IVec3, feet: Vec3, height: f32) -> bool {
    let min = block.as_vec3();
    let max = min + Vec3::ONE;
    let player_min = feet + Vec3::new(-PLAYER_RADIUS, 0.0, -PLAYER_RADIUS);
    let player_max = feet + Vec3::new(PLAYER_RADIUS, height, PLAYER_RADIUS);
    min.x < player_max.x
        && max.x > player_min.x
        && min.y < player_max.y
        && max.y > player_min.y
        && min.z < player_max.z
        && max.z > player_min.z
}

pub(crate) fn hotbar_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    mut state: ResMut<ClientState>,
    chat: Res<Chat>,
    view: Res<InventoryView>,
    popup: Res<PopupUi>,
    survival: Res<Survival>,
) {
    if chat.open || popup.is_open() || survival.dead {
        return;
    }

    const DIGITS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];

    // The inventory overlay owns the wheel and number keys while it is open.
    if !view.open {
        for (index, key) in DIGITS.iter().copied().enumerate() {
            if keys.just_pressed(key) {
                state.selected = index;
            }
        }

        for event in wheel.read() {
            if event.y > 0.0 {
                state.selected = (state.selected + 8) % 9;
            } else if event.y < 0.0 {
                state.selected = (state.selected + 1) % 9;
            }
        }

        // [ / ] cycle the selected slot through every palette block.
        if keys.just_pressed(KeyCode::BracketLeft) {
            let index = state.selected;
            state.hotbar[index] = cycle_palette_block(state.hotbar[index], false);
        }
        if keys.just_pressed(KeyCode::BracketRight) {
            let index = state.selected;
            state.hotbar[index] = cycle_palette_block(state.hotbar[index], true);
        }
    }

    if keys.just_pressed(KeyCode::F3) {
        state.show_debug = !state.show_debug;
    }
}

pub(crate) fn update_target_outline(
    target: Res<TargetBlock>,
    mut segments: Query<(&OutlineSegment, &mut Transform, &mut Visibility)>,
) {
    let center = target
        .0
        .map(|position| position.as_vec3() + Vec3::splat(0.5));

    for (segment, mut transform, mut visibility) in &mut segments {
        let Some(center) = center else {
            *visibility = Visibility::Hidden;
            continue;
        };
        *visibility = Visibility::Visible;

        let index = segment.0 as usize;
        let (offset, scale) = match index {
            0..=3 => {
                let y = if index % 2 == 0 { -0.5 } else { 0.5 };
                let z = if index < 2 { -0.5 } else { 0.5 };
                (Vec3::new(0.0, y, z) * 1.01, Vec3::new(1.02, 0.035, 0.035))
            }
            4..=7 => {
                let x = if index % 2 == 0 { -0.5 } else { 0.5 };
                let z = if index < 6 { -0.5 } else { 0.5 };
                (Vec3::new(x, 0.0, z) * 1.01, Vec3::new(0.035, 1.02, 0.035))
            }
            _ => {
                let x = if index % 2 == 0 { -0.5 } else { 0.5 };
                let y = if index < 10 { -0.5 } else { 0.5 };
                (Vec3::new(x, y, 0.0) * 1.01, Vec3::new(0.035, 0.035, 1.02))
            }
        };

        transform.translation = center + offset;
        transform.rotation = Quat::IDENTITY;
        transform.scale = scale;
    }
}

pub(crate) fn spawn_view(commands: &mut Commands, player: &Player) {
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 72.0f32.to_radians(),
            near: 0.05,
            far: 700.0,
            ..default()
        }),
        Transform::from_translation(player.eye()).with_rotation(player.rotation()),
        VoxelWorldCamera::<MainWorld>::default(),
        CameraMarker,
    ));

    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.95, 0.84),
            illuminance: 11_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(60.0, 120.0, 35.0).looking_at(Vec3::ZERO, Vec3::Y),
        CascadeShadowConfigBuilder {
            num_cascades: 3,
            maximum_distance: 260.0,
            ..default()
        }
        .build(),
    ));
}

pub(crate) fn spawn_outline(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let outline_mesh = meshes.add(Cuboid::from_size(Vec3::ONE));
    let outline_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.02, 0.02, 0.025),
        unlit: true,
        ..default()
    });
    for index in 0..12 {
        commands.spawn((
            Mesh3d(outline_mesh.clone()),
            MeshMaterial3d(outline_material.clone()),
            Transform::default(),
            Visibility::Hidden,
            OutlineSegment(index),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_cycling_steps_around_air() {
        assert_eq!(cycle_palette_block(blocks::GRASS, true), blocks::SAND);
        assert_eq!(cycle_palette_block(blocks::GRASS, false), blocks::DIRT);
        // Wraps past the last id and skips air on the way back to 1.
        let last = (blocks::BLOCK_COUNT - 1) as BlockId;
        assert_eq!(cycle_palette_block(last, true), 1);
        assert_eq!(cycle_palette_block(1, false), last);
    }

    #[test]
    fn palette_cycling_reaches_every_non_air_block() {
        let mut seen = std::collections::HashSet::new();
        let mut id = blocks::STONE;
        for _ in 0..blocks::BLOCK_COUNT {
            assert_ne!(id, blocks::AIR);
            seen.insert(id);
            id = cycle_palette_block(id, true);
        }
        assert_eq!(seen.len(), blocks::BLOCK_COUNT - 1);
    }
}
