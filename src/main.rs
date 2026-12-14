//! Pebble graphical client: Bevy + `bevy_voxel_world`.
//!
//! Offline (`cargo run`) renders a deterministic approximation of a Pebble
//! world. Online (`cargo run -- --online`) connects to the official server,
//! builds the world from `welcome.home_seed`, applies the server's edit
//! overlay and uploads local edits; see `network.rs` and `PROTOCOL.md`.

mod blocks;
mod network;
mod protocol;
mod terrain;

use std::collections::HashMap;
#[cfg(test)]
use std::io::{Read, Write};
#[cfg(test)]
use std::net::TcpStream;
use std::sync::Arc;
#[cfg(test)]
use std::time::{Duration, Instant};

use bevy::image::ImagePlugin;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseWheel};
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowResolution};
use bevy_voxel_world::custom_meshing::CHUNK_SIZE_F;
use bevy_voxel_world::prelude::*;

use blocks::BlockId;
#[cfg(test)]
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
#[cfg(test)]
use serde_json::{Value, json};
use terrain::{MAX_HEIGHT, Terrain};

#[cfg(test)]
use crate::protocol::codec::PacketCodec;
use network::{NetCommand, NetEvent, NetHandle, RealmBounds};

const EYE_HEIGHT: f32 = 1.62;
const PLAYER_RADIUS: f32 = 0.3;
const PLAYER_HEIGHT: f32 = 1.8;
const WALK_SPEED: f32 = 5.6;
const SPRINT_SPEED: f32 = 9.2;
const FLY_SPEED: f32 = 16.0;
const FLY_SPRINT_SPEED: f32 = 34.0;
const GRAVITY: f32 = 26.0;
const JUMP_SPEED: f32 = 8.6;
const MOUSE_SENSITIVITY: f32 = 0.0022;

const HOTBAR_DEFAULT: [BlockId; 9] = [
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

#[derive(Resource, Clone)]
struct MainWorld {
    terrain: Terrain,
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

#[derive(Resource)]
struct Player {
    position: Vec3,
    velocity: Vec3,
    yaw: f32,
    pitch: f32,
    fly: bool,
    on_ground: bool,
    spawn: Vec3,
}

impl Player {
    fn new(spawn: Vec3) -> Self {
        Self {
            position: spawn,
            velocity: Vec3::ZERO,
            yaw: 0.35,
            pitch: -0.15,
            fly: true,
            on_ground: false,
            spawn,
        }
    }

    fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * EYE_HEIGHT
    }

    fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }
}

#[derive(Resource)]
struct ClientState {
    selected: usize,
    hotbar: [BlockId; 9],
    show_debug: bool,
    locked: bool,
    ignore_click: bool,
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
struct TargetBlock(Option<IVec3>);

/// Connection state for the debug overlay; maintained by `net_sync`.
#[derive(Resource, Default)]
struct NetStatus {
    connected: bool,
    revision: Option<u64>,
    message: String,
}

/// Online-mode session handle. Always inserted as a resource; the inner
/// option is `None` in offline mode.
#[derive(Resource)]
struct Net(Option<NetHandle>);

#[derive(Component)]
struct CameraMarker;

#[derive(Component)]
struct DebugText;

#[derive(Component)]
struct SelectedLabel;

#[derive(Component)]
struct HotbarSlot(usize);

#[derive(Component)]
struct OutlineSegment(u8);

fn main() {
    let args = parse_args();
    if args.show_help {
        print_help();
        return;
    }

    let mut seed = args.seed;
    let mut net: Option<NetHandle> = None;
    let mut online_label = String::new();

    if args.online {
        let token = match network::load_token() {
            Ok(token) => token,
            Err(err) => {
                eprintln!("pebble_client: {err:#}");
                return;
            }
        };
        match network::connect(&args.name, &token, RealmBounds::square(args.world_size)) {
            Ok((info, handle)) => {
                seed = fold_seed(info.home_seed);
                online_label = info.player_name.clone();
                println!(
                    "pebble_client: online as {} ({}) | home seed {} terrain {}",
                    info.player_name, info.player_id, info.home_seed, info.home_terrain
                );
                if info.reconnect != token {
                    match std::fs::write("reconnect_token", format!("{}\n", info.reconnect)) {
                        Ok(()) => println!(
                            "pebble_client: reconnect token rotated; saved to reconnect_token"
                        ),
                        Err(err) => eprintln!(
                            "pebble_client: could not save rotated reconnect token: {err}"
                        ),
                    }
                }
                net = Some(handle);
            }
            Err(err) => {
                eprintln!("pebble_client: could not connect: {err:#}");
                return;
            }
        }
    }

    let terrain = Terrain::new(seed);
    let spawn = terrain.spawn_position();
    println!("pebble_client: seed {seed}, spawn {spawn:?}");

    let window_title = if online_label.is_empty() {
        format!("Pebble Client - world seed {seed}")
    } else {
        format!("Pebble Client - {online_label} (seed {seed})")
    };

    App::new()
        .insert_resource(ClearColor(Color::srgb(0.55, 0.72, 0.92)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.72, 0.82, 1.0),
            brightness: 420.0,
            ..default()
        })
        .insert_resource(Player::new(spawn))
        .insert_resource(ClientState::default())
        .insert_resource(TargetBlock::default())
        .insert_resource(Net(net))
        .insert_resource(NetStatus::default())
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: window_title,
                        resolution: WindowResolution::new(1280, 720),
                        ..default()
                    }),
                    primary_cursor_options: Some(CursorOptions {
                        visible: false,
                        grab_mode: CursorGrabMode::Locked,
                        ..default()
                    }),
                    ..default()
                })
                .set(ImagePlugin::default_nearest()),
        )
        .add_plugins(VoxelWorldPlugin::with_config(MainWorld { terrain }))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                cursor_lock,
                update_player,
                target_and_interact,
                hotbar_input,
                update_target_outline,
                net_sync,
                net_pose,
                update_ui,
            )
                .chain(),
        )
        .run();
}

/// Fold the server's u64 seed into the u32 the local terrain generator takes.
///
/// The local terrain is an approximation of Pebble's real generator either
/// way; this only has to be stable per realm.
fn fold_seed(seed: u64) -> u32 {
    (seed as u32) ^ ((seed >> 32) as u32)
}

struct Args {
    seed: u32,
    online: bool,
    name: String,
    world_size: i32,
    show_help: bool,
}

fn parse_args() -> Args {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(1)
        ^ (std::process::id().rotate_left(7));
    let mut online = false;
    let mut name = "qwen".to_string();
    let mut world_size = network::DEFAULT_WORLD_SIZE;
    let mut show_help = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" | "-s" => {
                if let Some(value) = args.next() {
                    match value.parse::<u32>() {
                        Ok(value) => seed = value,
                        Err(_) => eprintln!("ignoring invalid seed: {value}"),
                    }
                }
            }
            "--online" | "-o" => online = true,
            "--name" => {
                if let Some(value) = args.next() {
                    name = value;
                } else {
                    eprintln!("--name needs a value");
                }
            }
            "--world-size" => {
                if let Some(value) = args.next() {
                    match value.parse::<i32>() {
                        Ok(value) if value >= 2 => world_size = value,
                        Ok(_) => eprintln!("--world-size must be at least 2"),
                        Err(_) => eprintln!("ignoring invalid world size: {value}"),
                    }
                } else {
                    eprintln!("--world-size needs a value");
                }
            }
            "--help" | "-h" => show_help = true,
            other => eprintln!("ignoring unknown argument: {other}"),
        }
    }
    Args {
        seed,
        online,
        name,
        world_size,
        show_help,
    }
}

fn print_help() {
    println!(
        "pebble-client (Bevy + bevy_voxel_world)\n\n\
         USAGE:\n    pebble-client [--seed N] [--online] [--name NAME] [--world-size N]\n\n\
         OPTIONS:\n\
             --seed N        offline world seed (default: time-derived)\n\
             --online, -o    join the official server at pebbleworlds.com\n\
             --name NAME     account name for --online (default: qwen)\n\
             --world-size N  horizontal wrap size of the home realm for\n\
                             --online (default: 384; differs per account)\n\n\
         CONTROLS:\n\
             Mouse           look (cursor is locked on launch)\n\
             WASD            move\n\
             Space           jump / fly up\n\
             Ctrl            fly down\n\
             Shift           sprint\n\
             F               toggle fly / walk\n\
             Left click      break block\n\
             Right click     place selected block\n\
             1-9 / wheel     select hotbar block\n\
             F3              toggle debug overlay\n\
             Esc             release cursor (click to recapture)\n\
             R               respawn at the computed spawn point\n\n\
         Online mode reads the 64-hex reconnect token from ./reconnect_token\n\
         (or $PEBBLE_RECONNECT) and applies the server's edit overlay on top\n\
         of the approximated terrain. Offline terrain is a deterministic\n\
         approximation of Pebble's world generator."
    );
}

fn setup(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    player: Res<Player>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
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

    let font = asset_server.load("fonts/GoogleSans-Regular.ttf");
    let debug_font = TextFont::from(font.clone()).with_font_size(15.0);
    let label_font = TextFont::from(font.clone()).with_font_size(17.0);
    let slot_font = TextFont::from(font).with_font_size(13.0);

    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        })
        .with_children(|parent| {
            for (node, color) in [
                (
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(50.0),
                        top: Val::Percent(50.0),
                        width: Val::Px(2.0),
                        height: Val::Px(18.0),
                        margin: UiRect::px(-1.0, 0.0, -9.0, 0.0),
                        ..default()
                    },
                    Color::srgba(1.0, 1.0, 1.0, 0.9),
                ),
                (
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(50.0),
                        top: Val::Percent(50.0),
                        width: Val::Px(18.0),
                        height: Val::Px(2.0),
                        margin: UiRect::px(-9.0, 0.0, -1.0, 0.0),
                        ..default()
                    },
                    Color::srgba(1.0, 1.0, 1.0, 0.9),
                ),
            ] {
                parent.spawn((node, BackgroundColor(color)));
            }

            parent.spawn((
                Text::new("loading world..."),
                debug_font.clone(),
                TextColor(Color::WHITE),
                TextShadow::default(),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(12.0),
                    top: Val::Px(10.0),
                    ..default()
                },
                DebugText,
            ));
        });

    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            bottom: Val::Px(82.0),
            width: Val::Percent(100.0),
            height: Val::Px(26.0),
            display: Display::Flex,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|parent| {
            parent.spawn((
                Text::new("Grass"),
                label_font,
                TextColor(Color::WHITE),
                TextShadow::default(),
                SelectedLabel,
            ));
        });

    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            bottom: Val::Px(20.0),
            width: Val::Percent(100.0),
            height: Val::Px(52.0),
            display: Display::Flex,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|parent| {
            for (index, block) in HOTBAR_DEFAULT.iter().copied().enumerate() {
                let [r, g, b] = blocks::face_color(block);
                parent
                    .spawn((
                        Node {
                            width: Val::Px(46.0),
                            height: Val::Px(46.0),
                            border: UiRect::all(Val::Px(2.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb_u8(r, g, b)),
                        BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.7)),
                        HotbarSlot(index),
                    ))
                    .with_children(|slot| {
                        slot.spawn((
                            Text::new((index + 1).to_string()),
                            slot_font.clone(),
                            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                            TextShadow {
                                offset: Vec2::splat(1.0),
                                color: Color::srgba(0.0, 0.0, 0.0, 0.9),
                            },
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(3.0),
                                top: Val::Px(0.0),
                                ..default()
                            },
                        ));
                    });
            }
        });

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

fn cursor_lock(
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<ClientState>,
) {
    let Ok(mut cursor) = cursors.single_mut() else {
        return;
    };

    if keys.just_pressed(KeyCode::Escape) {
        state.locked = false;
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }

    if !state.locked && mouse.just_pressed(MouseButton::Left) {
        state.locked = true;
        state.ignore_click = true;
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
}

fn update_player(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    world: VoxelWorld<MainWorld>,
    mut player: ResMut<Player>,
    state: Res<ClientState>,
    mut camera: Query<&mut Transform, With<CameraMarker>>,
) {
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
        player.position = player.spawn;
        player.velocity = Vec3::ZERO;
        player.on_ground = false;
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
        player.velocity = input * speed + Vec3::Y * vertical * speed;
    } else {
        let speed = if sprinting { SPRINT_SPEED } else { WALK_SPEED };
        player.velocity.x = input.x * speed;
        player.velocity.z = input.z * speed;
        player.velocity.y -= GRAVITY * dt;

        if player.on_ground && keys.just_pressed(KeyCode::Space) {
            player.velocity.y = JUMP_SPEED;
            player.on_ground = false;
        }
    }

    let mut next = player.position;
    next.x += player.velocity.x * dt;
    if collides(&world, next) {
        next.x = player.position.x;
        player.velocity.x = 0.0;
    }

    next.z += player.velocity.z * dt;
    if collides(&world, next) {
        next.z = player.position.z;
        player.velocity.z = 0.0;
    }

    next.y += player.velocity.y * dt;
    if collides(&world, next) {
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

fn collides(world: &VoxelWorld<'_, '_, MainWorld>, feet: Vec3) -> bool {
    let min_x = (feet.x - PLAYER_RADIUS).floor() as i32;
    let max_x = (feet.x + PLAYER_RADIUS).floor() as i32;
    let min_y = feet.y.floor() as i32;
    let max_y = (feet.y + PLAYER_HEIGHT).floor() as i32;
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

fn target_and_interact(
    mouse: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<ClientState>,
    player: Res<Player>,
    camera: Query<&Transform, With<CameraMarker>>,
    mut target: ResMut<TargetBlock>,
    mut world: VoxelWorld<MainWorld>,
    net: Res<Net>,
) {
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
                if let Some(handle) = &net.0 {
                    handle.send(NetCommand::Edit {
                        position: position.to_array(),
                        state: 0,
                    });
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
        if player_intersects_block(position, player.position) {
            return;
        }
        if matches!(
            world.get_voxel(position),
            WorldVoxel::Air | WorldVoxel::Unset
        ) {
            let block = state.hotbar[state.selected];
            world.set_voxel(position, WorldVoxel::Solid(block));
            if let Some(handle) = &net.0 {
                handle.send(NetCommand::Edit {
                    position: position.to_array(),
                    state: blocks::to_pebble_state(block),
                });
            }
        }
    }
}

fn player_intersects_block(block: IVec3, feet: Vec3) -> bool {
    let min = block.as_vec3();
    let max = min + Vec3::ONE;
    let player_min = feet + Vec3::new(-PLAYER_RADIUS, 0.0, -PLAYER_RADIUS);
    let player_max = feet + Vec3::new(PLAYER_RADIUS, PLAYER_HEIGHT, PLAYER_RADIUS);
    min.x < player_max.x
        && max.x > player_min.x
        && min.y < player_max.y
        && max.y > player_min.y
        && min.z < player_max.z
        && max.z > player_min.z
}

fn hotbar_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    mut state: ResMut<ClientState>,
) {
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

    if keys.just_pressed(KeyCode::F3) {
        state.show_debug = !state.show_debug;
    }
}

fn update_target_outline(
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

fn update_ui(
    player: Res<Player>,
    state: Res<ClientState>,
    target: Res<TargetBlock>,
    time: Res<Time>,
    status: Res<NetStatus>,
    mut debug_text: Query<&mut Text, With<DebugText>>,
    mut selected_label: Query<&mut Text, (With<SelectedLabel>, Without<DebugText>)>,
    mut slots: Query<(&HotbarSlot, &mut BorderColor)>,
) {
    let selected_block = state.hotbar[state.selected];
    let selected_name = blocks::def_of(selected_block).name;

    if let Ok(mut text) = selected_label.single_mut() {
        text.0 = selected_name.to_string();
    }

    if let Ok(mut text) = debug_text.single_mut() {
        if state.show_debug {
            let fps = 1.0 / time.delta_secs().max(0.0001);
            let mode = if player.fly { "fly" } else { "walk" };
            let target = target
                .0
                .map(|position| format!("{}, {}, {}", position.x, position.y, position.z))
                .unwrap_or_else(|| "none".to_string());
            let net_line = if status.message.is_empty() && status.revision.is_none() {
                "net: offline".to_string()
            } else {
                let revision = status
                    .revision
                    .map(|revision| format!(" (rev {revision})"))
                    .unwrap_or_default();
                format!("net: {}{revision}", status.message)
            };
            text.0 = format!(
                "Pebble Client (Bevy voxel milestone)\n\
                 {fps:5.1} fps | {mode} | eye {:.1}, {:.1}, {:.1}\n\
                 feet {:.1}, {:.1}, {:.1}\n\
                 target {target}\n\
                 selected {} ({})\n\
                 {net_line}\n\n\
                 WASD move | Space up/jump | Ctrl down | Shift sprint\n\
                 F fly/walk | LMB break | RMB place | 1-9/wheel hotbar\n\
                 F3 debug | Esc release cursor | R respawn",
                player.eye().x,
                player.eye().y,
                player.eye().z,
                player.position.x,
                player.position.y,
                player.position.z,
                state.selected + 1,
                selected_name,
            );
        } else {
            text.0 = format!(
                "WASD move | Space up/jump | F fly/walk | LMB break | RMB place\n\
                 selected {} ({}) | F3 debug | Esc cursor | R respawn",
                state.selected + 1,
                selected_name
            );
        }
    }

    for (slot, mut border) in &mut slots {
        let color = if slot.0 == state.selected {
            Color::srgb(1.0, 0.82, 0.22)
        } else {
            Color::srgba(0.0, 0.0, 0.0, 0.7)
        };
        *border = BorderColor::all(color);
    }
}

// ---------------------------------------------------------------------------
// Online mode: drain worker events, apply server edits, report movement.
// ---------------------------------------------------------------------------

fn net_sync(
    mut world: VoxelWorld<MainWorld>,
    net: Res<Net>,
    mut status: ResMut<NetStatus>,
    mut pending: Local<Vec<NetEvent>>,
    mut exit: MessageReader<AppExit>,
) {
    let Some(handle) = &net.0 else {
        return;
    };

    pending.clear();
    handle.drain(&mut pending);

    for event in pending.drain(..) {
        match event {
            NetEvent::Joined {
                terrain,
                revision,
                editable,
            } => {
                status.connected = true;
                status.revision = Some(revision);
                status.message =
                    format!("joined home realm (terrain {terrain}, editable {editable})");
            }
            NetEvent::Snapshot {
                revision,
                cells,
                complete,
            } => {
                let count = cells.len();
                for (position, state) in &cells {
                    apply_wire_state(&mut world, *position, *state);
                }
                status.revision = Some(revision);
                status.message = if complete {
                    format!("snapshot: {count} edited cells")
                } else {
                    format!("snapshot page incomplete: {count} cells so far")
                };
            }
            NetEvent::BlocksChanged { revision, edits } => {
                for (position, state) in &edits {
                    apply_wire_state(&mut world, *position, *state);
                }
                status.revision = Some(revision);
            }
            NetEvent::Error(message) => {
                status.message = format!("server: {message}");
                println!("pebble_client: server error: {message}");
            }
            NetEvent::Disconnected(message) => {
                status.connected = false;
                status.message = format!("disconnected: {message}");
                println!("pebble_client: disconnected: {message}");
            }
        }
    }

    for _ in exit.read() {
        handle.send(NetCommand::Leave);
        handle.send(NetCommand::Shutdown);
    }
}

/// Apply a wire `state` to the voxel world through the local block bridge.
fn apply_wire_state(world: &mut VoxelWorld<MainWorld>, position: [i32; 3], state: u16) {
    let block = blocks::from_pebble_state(state);
    let voxel = if block == blocks::AIR {
        WorldVoxel::Air
    } else {
        WorldVoxel::Solid(block)
    };
    world.set_voxel(IVec3::new(position[0], position[1], position[2]), voxel);
}

/// Report movement to the server at ~10 Hz, matching captured cadence.
fn net_pose(player: Res<Player>, net: Res<Net>, time: Res<Time>, mut accumulator: Local<f32>) {
    let Some(handle) = &net.0 else {
        return;
    };
    *accumulator += time.delta_secs();
    if *accumulator < 0.1 {
        return;
    }
    *accumulator = 0.0;
    handle.send(NetCommand::Pose {
        position: [player.position.x, player.position.y, player.position.z],
        yaw: player.yaw,
    });
}

// ---------------------------------------------------------------------------
// Live protocol verification against the official server.
//
// `cargo test --release -- --ignored --nocapture cells`
//
// Requires internet. Reads the 64-hex reconnect token from the gitignored
// `reconnect_token` file at the repo root (account `qwen`); the server may
// rotate it per session — refresh that file from `welcome.reconnect` if the
// handshake is rejected. See AGENTS.md for the token sources.
// ---------------------------------------------------------------------------

#[cfg(test)]
const LIVE_NAME: &str = "qwen";
#[cfg(test)]
const LIVE_RECONNECT: &str = include_str!("../reconnect_token");

/// `include_str!` keeps the file's trailing newline; the wire token must be
/// exactly 64 hex characters, so trim at use sites.
#[cfg(test)]
fn live_token() -> &'static str {
    LIVE_RECONNECT.trim()
}
#[cfg(test)]
const LIVE_BUILD: u64 = 2026121207;
#[cfg(test)]
const LIVE_SERVER: &str = "pebbleworlds.com";
#[cfg(test)]
const LIVE_PORT: u16 = 28443;

#[cfg(test)]
type LiveStream = StreamOwned<ClientConnection, TcpStream>;

#[cfg(test)]
fn live_connect() -> anyhow::Result<LiveStream> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();

    let tcp = TcpStream::connect((LIVE_SERVER, LIVE_PORT))?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(10)))?;

    let server_name = LIVE_SERVER.to_owned().try_into()?;
    let connection = ClientConnection::new(Arc::new(config), server_name)?;

    Ok(StreamOwned::new(connection, tcp))
}

#[cfg(test)]
fn live_send(stream: &mut LiveStream, packet: &Value) -> anyhow::Result<()> {
    let encoded = PacketCodec::encode(packet).map_err(|err| anyhow::anyhow!("{err:?}"))?;
    stream.write_all(&encoded)?;
    Ok(())
}

/// Read frames until one of type `want` arrives, ignoring everything else.
///
/// Fails fast on `error`, `update_required` and `blocks_rejected`.
#[cfg(test)]
fn live_recv(
    stream: &mut LiveStream,
    codec: &mut PacketCodec,
    want: &str,
) -> anyhow::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut buffer = [0u8; 16 * 1024];

    loop {
        while let Some(packet) = codec
            .decode::<Value>()
            .map_err(|err| anyhow::anyhow!("{err:?}"))?
        {
            match packet["type"].as_str() {
                Some(kind) if kind == want => return Ok(packet),
                Some("error") => anyhow::bail!("server error: {packet}"),
                Some("update_required") => anyhow::bail!("server wants another build: {packet}"),
                Some("blocks_rejected") if want != "blocks_rejected" => {
                    anyhow::bail!("edit rejected: {packet}")
                }
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for {want}");
        }

        match stream.read(&mut buffer) {
            Ok(0) => anyhow::bail!("server closed the connection while waiting for {want}"),
            Ok(read) => codec.feed(&buffer[..read]),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Request the realm's block snapshot and decode its `cells` overlay.
#[cfg(test)]
fn live_snapshot(
    stream: &mut LiveStream,
    codec: &mut PacketCodec,
    realm: &Value,
) -> anyhow::Result<(u64, Vec<protocol::cells::Cell>)> {
    live_send(
        stream,
        &json!({"type": "get_block_snapshot", "realm": realm}),
    )?;

    let snapshot = live_recv(stream, codec, "block_snapshot_cells")?;

    assert_eq!(
        snapshot["realm"], *realm,
        "snapshot for another realm: {snapshot}"
    );
    assert_eq!(
        snapshot["complete"], true,
        "paged snapshots are not handled: {snapshot}"
    );

    let payload = snapshot["cells"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("snapshot has no cells: {snapshot}"))?;

    let bytes = protocol::cells::base64_decode(payload)
        .map_err(|err| anyhow::anyhow!("invalid cells base64: {err}"))?;
    let cells = protocol::cells::decode(&bytes)?;

    let revision = snapshot["revision"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("snapshot has no revision: {snapshot}"))?;

    println!(
        "snapshot revision {revision} -> {} cells ({} bytes)",
        cells.len(),
        bytes.len()
    );

    Ok((revision, cells))
}

#[cfg(test)]
fn sorted(cells: &[protocol::cells::Cell]) -> Vec<protocol::cells::Cell> {
    let mut sorted = cells.to_vec();
    sorted.sort_by_key(|cell| (cell.x, cell.z, cell.y));
    sorted
}

/// End-to-end check of the `cells` record layout against the live server:
/// handshake -> join -> snapshot -> edit one cell -> re-snapshot -> restore.
#[test]
#[ignore = "Requires an internet connection and the official Pebble server"]
fn verifies_cells_layout_against_live_server() -> anyhow::Result<()> {
    let mut stream = live_connect()?;
    let mut codec = PacketCodec::new();

    // --- handshake -------------------------------------------------------
    live_send(
        &mut stream,
        &json!({
            "type": "hello",
            "version": 4,
            "name": LIVE_NAME,
            "invite": null,
            "reconnect": live_token(),
            "build": LIVE_BUILD,
        }),
    )?;

    let welcome = live_recv(&mut stream, &mut codec, "welcome")?;
    assert_eq!(
        welcome["version"], 4,
        "unexpected protocol version: {welcome}"
    );

    let player_id = welcome["player"]["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("welcome has no player id: {welcome}"))?
        .to_owned();

    println!(
        "welcome: {} ({player_id}); reconnect rotated: {}",
        welcome["player"]["name"],
        welcome["reconnect"]
            .as_str()
            .is_some_and(|token| token != live_token()),
    );

    // --- join home -------------------------------------------------------
    let realm = json!({"kind": "home", "owner": player_id});

    live_send(&mut stream, &json!({"type": "join", "realm": realm}))?;

    let joined = live_recv(&mut stream, &mut codec, "joined")?;
    assert_eq!(joined["realm"], realm, "joined another realm: {joined}");
    assert_eq!(
        joined["seed"], welcome["home_seed"],
        "joined.seed != welcome.home_seed"
    );
    assert_eq!(
        joined["terrain"], welcome["home_terrain"],
        "joined.terrain != welcome.home_terrain"
    );
    assert_eq!(
        joined["editable"], true,
        "home realm is not editable: {joined}"
    );

    // --- baseline snapshot ------------------------------------------------
    let (base_revision, baseline) = live_snapshot(&mut stream, &mut codec, &realm)?;
    for cell in sorted(&baseline) {
        println!("  {cell:?}");
    }

    // --- edit one overlay cell and prove the record field order -----------
    let target = baseline
        .iter()
        .copied()
        .find(|cell| cell.x == 49 && cell.z == 172 && cell.y == 65)
        .or_else(|| {
            baseline
                .iter()
                .copied()
                .find(|cell| cell.x != cell.z && cell.state != 0)
        })
        .ok_or_else(|| anyhow::anyhow!("no usable overlay cell in {baseline:?}"))?;

    let test_state = if target.state == 3206 { 3202 } else { 3206 };
    // JSON positions are [x, y, z]; the record stores them as (x, z, y).
    let position = json!([target.x, target.y, target.z]);

    println!(
        "editing position {position}: state {} -> {test_state} (predicted record x={} z={} y={})",
        target.state, target.x, target.z, target.y,
    );

    live_send(
        &mut stream,
        &json!({
            "type": "edit_blocks",
            "realm": realm,
            "edits": [{"position": position, "state": test_state}],
        }),
    )?;

    let changed = live_recv(&mut stream, &mut codec, "blocks_changed")?;
    assert_eq!(
        changed["revision"].as_u64(),
        Some(base_revision + 1),
        "revision did not bump: {changed}"
    );
    assert_eq!(
        changed["by"].as_str(),
        Some(player_id.as_str()),
        "edited by someone else: {changed}"
    );
    assert_eq!(
        changed["edits"][0]["position"], position,
        "server echoed another position: {changed}"
    );
    assert_eq!(
        changed["edits"][0]["state"], test_state,
        "server echoed another state: {changed}"
    );

    let (edit_revision, after) = live_snapshot(&mut stream, &mut codec, &realm)?;
    assert_eq!(
        edit_revision,
        base_revision + 1,
        "snapshot revision did not follow the edit"
    );

    let states = |cells: &[protocol::cells::Cell]| {
        cells
            .iter()
            .map(|cell| ((cell.x, cell.z, cell.y), cell.state))
            .collect::<HashMap<_, _>>()
    };

    let before = states(&baseline);
    let now = states(&after);
    assert_eq!(
        before.len(),
        baseline.len(),
        "duplicate record keys in baseline"
    );
    assert_eq!(now.len(), after.len(), "duplicate record keys after edit");

    let predicted = (target.x, target.z, target.y);
    let diff: Vec<_> = now
        .iter()
        .filter_map(|(key, state)| match before.get(key) {
            Some(old) if old != state => Some((*key, *old, *state)),
            None => Some((*key, 0, *state)),
            Some(_) => None,
        })
        .collect();

    assert_eq!(
        diff,
        vec![(predicted, target.state, test_state)],
        "the edit did not land on the record predicted by the (x, z, y, state) layout; \
         baseline={before:?} after={now:?}",
    );

    // --- restore the world to its exact baseline ---------------------------
    live_send(
        &mut stream,
        &json!({
            "type": "edit_blocks",
            "realm": realm,
            "edits": [{"position": position, "state": target.state}],
        }),
    )?;

    let restored = live_recv(&mut stream, &mut codec, "blocks_changed")?;
    assert_eq!(
        restored["revision"].as_u64(),
        Some(base_revision + 2),
        "restore did not bump: {restored}"
    );
    assert_eq!(
        restored["edits"][0]["state"], target.state,
        "restore echoed wrong state: {restored}"
    );

    let (final_revision, final_cells) = live_snapshot(&mut stream, &mut codec, &realm)?;
    assert_eq!(final_revision, base_revision + 2, "final revision mismatch");
    assert_eq!(
        sorted(&final_cells),
        sorted(&baseline),
        "world was not restored to the baseline overlay"
    );

    // Close the session the way the official client does, so the next live
    // test does not collide with a lingering session on the same token.
    live_send(&mut stream, &json!({"type": "leaving", "why": "title"}))?;
    std::thread::sleep(Duration::from_millis(200));

    println!(
        "cells layout verified live: {} records, edit round-trip at {position} restored cleanly",
        baseline.len(),
    );

    Ok(())
}

/// Regression test: `hello.name` must match the token's account.
///
/// A valid-format but mismatched name is rejected as
/// `reconnect credentials were not accepted` (verified solo against the live
/// server after a gap, with the matching-name control passing). If this test
/// ever sees a `welcome`, the server started ignoring `name` and the docs
/// (`README.md`, `PROTOCOL.md`) need updating.
#[test]
#[ignore = "Requires an internet connection and the official Pebble server"]
fn hello_name_must_match_reconnect_account() -> anyhow::Result<()> {
    let mut stream = live_connect()?;
    let mut codec = PacketCodec::new();

    live_send(
        &mut stream,
        &json!({
            "type": "hello",
            "version": 4,
            "name": "pebble_probe_123",
            "invite": null,
            "reconnect": live_token(),
            "build": LIVE_BUILD,
        }),
    )?;

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut buffer = [0u8; 16 * 1024];
    loop {
        while let Some(packet) = codec
            .decode::<Value>()
            .map_err(|err| anyhow::anyhow!("{err:?}"))?
        {
            match packet["type"].as_str() {
                Some("welcome") => anyhow::bail!(
                    "server accepted a mismatched name ({:?}); `name` is now \
                     ignored - update README.md and PROTOCOL.md",
                    packet["player"]["name"]
                ),
                Some("error") => {
                    println!("mismatched name rejected as expected: {packet}");
                    return Ok(());
                }
                _ => {}
            }
        }

        if Instant::now() >= deadline {
            anyhow::bail!("no welcome/error within 15s (network problem, not name validation)");
        }
        match stream.read(&mut buffer) {
            Ok(0) => anyhow::bail!("server closed the connection without answering"),
            Ok(read) => codec.feed(&buffer[..read]),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err.into()),
        }
    }
}
