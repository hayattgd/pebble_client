use bevy::image::ImagePlugin;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowResolution};
use bevy_voxel_world::prelude::*;

use crate::blocks;
use crate::chat::Chat;
use crate::chat::{CHAT_HISTORY_FILE, chat_input, update_chat_ui};
use crate::cli::{parse_args, print_help};
use crate::lua::{LuaMods, lua_world_sync};
use crate::network::{self, JoinRealm, NetHandle, RealmBounds};
use crate::player::{
    ClientState, Player, TargetBlock, hotbar_input, target_and_interact, update_player,
    update_target_outline,
};
use crate::session::{
    Net, NetStatus, RealmDirectory, RemotePlayerVisuals, RemotePlayers, ServerRoster, net_pose,
    net_sync, sync_remote_players,
};
use crate::survival::{GameMode, Survival, survival_update};
use crate::terrain::Terrain;
use crate::ui::hud::update_ui;
use crate::ui::inventory::{
    IconAtlas, InventoryView, block_drag_end, block_drag_start, block_drop, inventory_input,
    inventory_pointer_out, inventory_pointer_over, rebuild_inventory_grid,
    update_creative_hotbar_slots, update_drag_ghost, update_inventory_slots, update_inventory_ui,
};
use crate::ui::popup::{PopupUi, popup_system};
use crate::world::{
    MainWorld, PendingWorldLoad, WorldSaveConfig, WorldSeed, apply_pending_world_load,
    autosave_world,
};
use crate::world_save::WorldEdits;

pub(crate) fn run() {
    let args = parse_args();
    if args.show_help {
        print_help();
        return;
    }

    let mut seed = args.seed;
    let mut net: Option<NetHandle> = None;
    let mut online_label = String::new();
    let mut self_id = String::new();
    let realm = if args.hall {
        JoinRealm::Hall
    } else {
        JoinRealm::Home
    };

    if args.online {
        let token = match network::load_token() {
            Ok(token) => token,
            Err(err) => {
                eprintln!("pebble_client: {err:#}");
                return;
            }
        };
        match network::connect(
            &args.name,
            &token,
            RealmBounds::square(args.world_size),
            realm,
        ) {
            Ok((info, handle)) => {
                seed = fold_seed(info.home_seed);
                online_label = info.player_name.clone();
                self_id = info.player_id.clone();
                println!(
                    "pebble_client: online as {} ({}) | home seed {} terrain {}",
                    info.player_name, info.player_id, info.home_seed, info.home_terrain
                );
                if realm == JoinRealm::Hall {
                    println!(
                        "pebble_client: joined the hall; global chat from hall players is visible"
                    );
                }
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
    } else if args.hall {
        format!("Pebble Client - {online_label} @ hall (seed {seed})")
    } else {
        format!("Pebble Client - {online_label} (seed {seed})")
    };

    let mut chat = Chat::with_history(CHAT_HISTORY_FILE);
    let mut lua_mods = LuaMods::load();
    for line in lua_mods.drain_chat() {
        chat.push_system(line);
    }
    let world_save = WorldSaveConfig {
        default_name: if args.hall { "hall" } else { "home" }.to_owned(),
        autosave: args.world.clone(),
    };
    let survival = Survival::new(if args.survival {
        GameMode::Survival
    } else {
        GameMode::Creative
    });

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
        .insert_resource(RemotePlayers {
            self_id,
            ..default()
        })
        .insert_resource(RemotePlayerVisuals::default())
        .insert_resource(NetStatus::default())
        .insert_resource(RealmDirectory::default())
        .insert_resource(ServerRoster::default())
        .insert_resource(WorldEdits::default())
        .insert_resource(survival)
        .insert_resource(world_save)
        .insert_resource(PendingWorldLoad(args.world.clone()))
        .insert_resource(WorldSeed(seed))
        .insert_resource(chat)
        .insert_non_send(lua_mods)
        .insert_resource(PopupUi::default())
        .insert_resource(InventoryView::default())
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
        .add_observer(block_drag_start)
        .add_observer(block_drag_end)
        .add_observer(block_drop)
        .add_observer(inventory_pointer_over)
        .add_observer(inventory_pointer_out)
        .add_systems(
            Update,
            (
                (
                    cursor_lock,
                    chat_input,
                    popup_system,
                    lua_world_sync,
                    inventory_input,
                    update_player,
                    survival_update,
                    target_and_interact,
                    hotbar_input,
                    rebuild_inventory_grid,
                    update_inventory_slots,
                    update_creative_hotbar_slots,
                    update_target_outline,
                    apply_pending_world_load,
                )
                    .chain(),
                (
                    net_sync,
                    net_pose,
                    sync_remote_players,
                    update_ui,
                    update_chat_ui,
                    update_inventory_ui,
                    update_drag_ghost,
                )
                    .chain(),
                autosave_world,
            )
                .chain(),
        )
        .run();
}

/// Fold the server's u64 seed into the u32 the local terrain generator takes.
///
/// The local terrain is an approximation of Pebble's real generator either
/// way; this only has to be stable per realm.
pub(crate) fn fold_seed(seed: u64) -> u32 {
    (seed as u32) ^ ((seed >> 32) as u32)
}

pub(crate) fn cursor_lock(
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<ClientState>,
    chat: Res<Chat>,
    view: Res<InventoryView>,
    popup: Res<PopupUi>,
) {
    // While the chat composer is open, Esc/Enter belong to it.
    if chat.open || popup.is_open() {
        return;
    }
    // The inventory overlay needs a free cursor; clicking its slots must not
    // take the cursor back.
    if view.open {
        return;
    }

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

/// Release the cursor so the chat composer is usable.
pub(crate) fn release_cursor(
    cursors: &mut Query<&mut CursorOptions, With<PrimaryWindow>>,
    state: &mut ClientState,
) {
    state.locked = false;
    if let Ok(mut cursor) = cursors.single_mut() {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
}

/// Recapture the cursor after a chat line is sent or cancelled.
pub(crate) fn grab_cursor(
    cursors: &mut Query<&mut CursorOptions, With<PrimaryWindow>>,
    state: &mut ClientState,
) {
    state.locked = true;
    state.ignore_click = true;
    if let Ok(mut cursor) = cursors.single_mut() {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
}

pub(crate) fn setup(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut atlas_layouts: ResMut<Assets<TextureAtlasLayout>>,
    player: Res<Player>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    crate::player::spawn_view(&mut commands, &player);

    let font = asset_server.load("fonts/GoogleSans-Regular.ttf");
    let debug_font = TextFont::from(font.clone()).with_font_size(15.0);
    let label_font = TextFont::from(font.clone()).with_font_size(17.0);
    let slot_font = TextFont::from(font).with_font_size(13.0);
    let chat_font = slot_font.clone().with_font_size(14.0);
    let hint_font = slot_font.clone().with_font_size(12.0);
    let header_font = slot_font.clone().with_font_size(17.0);

    let icons = IconAtlas {
        image: asset_server.load("block_icons.png"),
        layout: atlas_layouts.add(TextureAtlasLayout::from_grid(
            UVec2::splat(16),
            1,
            blocks::TILE_COUNT,
            None,
            None,
        )),
    };
    commands.insert_resource(icons.clone());

    crate::ui::hud::spawn(&mut commands, debug_font, label_font, slot_font, &icons);
    crate::chat::spawn_ui(&mut commands, chat_font, hint_font.clone());
    crate::ui::inventory::spawn_ui(&mut commands, header_font, hint_font, &icons);
    crate::ui::popup::spawn_ui(&mut commands);
    crate::player::spawn_outline(&mut commands, &mut meshes, &mut materials);
}
