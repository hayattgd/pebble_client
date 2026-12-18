use std::collections::HashMap;

use bevy::prelude::*;
use bevy_voxel_world::prelude::*;

use crate::chat::{Chat, ChatChannel, ChatLine};
use crate::network::{self, NetCommand, NetEvent, NetHandle};
use crate::player::Player;
use crate::pose::{self, Pose};
use crate::ui::inventory::InventoryView;
use crate::world::{MainWorld, apply_wire_state};

/// Connection state for the debug overlay; maintained by `net_sync`.
#[derive(Resource)]
pub(crate) struct NetStatus {
    pub(crate) connected: bool,
    pub(crate) revision: Option<u64>,
    pub(crate) message: String,
    /// `joined.editable`: false in the hall, where edits are local-only.
    pub(crate) editable: bool,
    /// `joined.realm.kind` of the realm we are in, used to tag chat from other
    /// realms (or `None` while offline/unknown).
    pub(crate) realm: Option<String>,
}

impl Default for NetStatus {
    fn default() -> Self {
        Self {
            connected: false,
            revision: None,
            message: String::new(),
            editable: true,
            realm: None,
        }
    }
}

/// Online-mode session handle. Always inserted as a resource; the inner
/// option is `None` in offline mode.
#[derive(Resource)]
pub(crate) struct Net(pub(crate) Option<NetHandle>);

/// Every player connected to the server, from the latest `roster` packet.
#[derive(Resource, Default)]
pub(crate) struct ServerRoster {
    pub(crate) players: Vec<network::RosterPlayer>,
}

/// Dimension directory learned from `realms` / `dimension_directory` /
/// `dimension_entries`, plus the current realm identity for `;realm`.
#[derive(Resource, Default)]
pub(crate) struct RealmDirectory {
    pub(crate) entries: Vec<network::RealmEntry>,
    pub(crate) current_kind: Option<String>,
    pub(crate) current_key: Option<String>,
}

impl RealmDirectory {
    /// Insert new entries, updating the title of entries already known.
    pub(crate) fn merge(&mut self, entries: &[network::RealmEntry]) {
        for entry in entries {
            match self.entries.iter_mut().find(|known| known.key == entry.key) {
                Some(known) => {
                    if !entry.title.is_empty() && entry.title != entry.key {
                        known.title = entry.title.clone();
                    }
                }
                None => self.entries.push(entry.clone()),
            }
        }
    }

    /// Resolve a `/realm` argument by key or case-insensitive title.
    pub(crate) fn resolve(&self, name: &str) -> Option<&network::RealmEntry> {
        let needle = name.trim();
        self.entries
            .iter()
            .find(|entry| entry.key.eq_ignore_ascii_case(needle))
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|entry| entry.title.eq_ignore_ascii_case(needle))
            })
    }

    pub(crate) fn current_label(&self) -> String {
        match (&self.current_kind, &self.current_key) {
            (Some(kind), Some(key)) if kind == "dimension" => {
                let title = self
                    .entries
                    .iter()
                    .find(|entry| &entry.key == key)
                    .map(|entry| entry.title.as_str())
                    .unwrap_or(key.as_str());
                format!("dimension {title} ({key})")
            }
            (Some(kind), Some(key)) if kind == "home" => format!("home {key}"),
            (Some(kind), _) => kind.clone(),
            (None, _) => "offline".to_owned(),
        }
    }
}

/// Capsule marker for another player seen in the joined realm.
#[derive(Component)]
pub(crate) struct RemotePlayerMarker {
    pub(crate) id: String,
}

/// Latest pose of one relayed player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RemotePlayerState {
    /// Local feet position (same space as [`Player::position`]).
    pub(crate) position: [f32; 3],
    pub(crate) yaw: f32,
    /// Pose decoded from the relayed `motion` u64.
    pub(crate) pose: Pose,
    /// `Time::elapsed_secs_f64` of the last `poses` frame carrying this id.
    pub(crate) last_seen: f64,
}

/// Players the server currently relays for the joined realm.
///
/// `poses` is an ~20 Hz stream, so entries are kept (not cleared per frame)
/// and expired by age instead; that also covers realms that only send deltas.
#[derive(Resource, Default)]
pub(crate) struct RemotePlayers {
    pub(crate) players: HashMap<String, RemotePlayerState>,
    /// Our own player id: the server includes it in `poses`, but a capsule on
    /// our own head would just block the camera.
    pub(crate) self_id: String,
}

/// Record a `poses` batch, dropping our own avatar.
pub(crate) fn remember_poses(remote: &mut RemotePlayers, poses: &[network::PlayerPose], now: f64) {
    for pose in poses {
        if pose.id == remote.self_id {
            continue;
        }
        remote.players.insert(
            pose.id.clone(),
            RemotePlayerState {
                position: pose.position,
                yaw: pose.yaw,
                pose: Pose::from_motion(pose.motion.unwrap_or(0)),
                last_seen: now,
            },
        );
    }
}

/// Shared mesh/material assets for remote-player capsules, created lazily.
#[derive(Resource, Default)]
pub(crate) struct RemotePlayerVisuals {
    pub(crate) mesh: Option<Handle<Mesh>>,
    pub(crate) materials: HashMap<u8, Handle<StandardMaterial>>,
}

pub(crate) const REMOTE_PLAYER_TIMEOUT: f64 = 5.0;
pub(crate) const REMOTE_CAPSULE_RADIUS: f32 = 0.3;
/// Capsule length between the caps; with the two 0.3 caps this is 1.8 m tall,
/// the same height the local player uses.
pub(crate) const REMOTE_CAPSULE_LENGTH: f32 = 1.2;
pub(crate) const REMOTE_CAPSULE_CENTER: f32 = REMOTE_CAPSULE_RADIUS + REMOTE_CAPSULE_LENGTH / 2.0;

/// A small fixed palette; the index is a stable hash of the player id.
pub(crate) const REMOTE_PLAYER_COLORS: [[u8; 3]; 6] = [
    [222, 120, 80],
    [110, 190, 120],
    [120, 160, 235],
    [230, 200, 100],
    [180, 130, 220],
    [120, 205, 205],
];

/// Stable per-player colour index (FNV-1a over the id).
pub(crate) fn remote_color_index(id: &str) -> u8 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in id.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash % REMOTE_PLAYER_COLORS.len() as u32) as u8
}

// ---------------------------------------------------------------------------
// Online mode: drain worker events, apply server edits, report movement.
// ---------------------------------------------------------------------------

pub(crate) fn net_sync(
    mut world: VoxelWorld<MainWorld>,
    net: Res<Net>,
    time: Res<Time>,
    mut status: ResMut<NetStatus>,
    mut chat: ResMut<Chat>,
    mut view: ResMut<InventoryView>,
    mut remote: ResMut<RemotePlayers>,
    mut directory: ResMut<RealmDirectory>,
    mut roster: ResMut<ServerRoster>,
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
                realm,
                realm_key,
            } => {
                status.connected = true;
                status.editable = editable;
                status.revision = Some(revision);
                status.realm = realm.clone();
                directory.current_kind = realm.clone();
                directory.current_key = realm_key;
                // Poses from the previous realm are stale after a realm switch.
                remote.players.clear();
                let realm = realm.unwrap_or_else(|| "?".to_owned());
                status.message = format!("joined {realm} (terrain {terrain}, editable {editable})");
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
                status.message = if complete && count == 0 {
                    format!(
                        "snapshot: no server edits (revision {revision}); terrain is generated locally"
                    )
                } else if complete {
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
            NetEvent::Chat(message) => {
                let channel = if message.friends {
                    ChatChannel::Friends
                } else if message.global {
                    ChatChannel::Global
                } else {
                    ChatChannel::World
                };
                // Only tag the sender's realm when it is not ours: the server
                // delivers same-realm lines constantly, and tagging those
                // would be noise.
                let realm = message
                    .realm
                    .filter(|realm| Some(realm) != status.realm.as_ref());
                chat.push(ChatLine {
                    from: message.from_name,
                    text: message.text,
                    channel,
                    realm,
                });
            }
            NetEvent::Notice(text) => chat.push_system(text),
            NetEvent::Poses(poses) => {
                remember_poses(&mut remote, &poses, time.elapsed_secs_f64());
            }
            NetEvent::RealmDirectory(entries) => {
                directory.merge(&entries);
            }
            NetEvent::Roster(players) => {
                roster.players = players;
            }
            NetEvent::NameStyles(styles) => {
                if !styles.is_empty() {
                    println!("pebble_client: name styles: {styles:?}");
                }
            }
            NetEvent::Inventory(inventory) => {
                let selected = inventory.selected;
                view.inventory = Some(inventory);
                view.profile_empty = false;
                view.selected = None;
                view.hovered = None;
                view.held = Some(selected.min(8));
                view.dirty = true;
            }
            NetEvent::InventoryEmpty => {
                view.inventory = None;
                view.profile_empty = true;
                view.selected = None;
                view.hovered = None;
                view.held = None;
                view.dirty = true;
                println!("pebble_client: progress: empty sentinel (new account)");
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

/// Report movement to the server at ~10 Hz, matching captured cadence.
pub(crate) fn net_pose(
    player: Res<Player>,
    net: Res<Net>,
    time: Res<Time>,
    mut accumulator: Local<f32>,
    mut last_pose: Local<Option<Pose>>,
) {
    let Some(handle) = &net.0 else {
        return;
    };
    *accumulator += time.delta_secs();
    // A pose toggle is a state change, not movement: send it on the next frame
    // instead of waiting for the 10 Hz tick, so sit/crawl/ride reach the
    // server immediately.
    let pose_changed = *last_pose != Some(player.pose);
    if !pose_changed && *accumulator < 0.1 {
        return;
    }
    *accumulator = 0.0;
    *last_pose = Some(player.pose);
    let motion = pose::pack_motion(
        player.pose,
        player.pitch,
        player.fly,
        player.on_ground,
        time.elapsed_secs_f64() * 1000.0,
    );
    handle.send(NetCommand::Pose {
        position: [player.position.x, player.position.y, player.position.z],
        yaw: player.yaw,
        motion,
    });
}

/// Mirror [`RemotePlayers`] into capsule markers: one capsule per other
/// player in the joined realm, expired after [`REMOTE_PLAYER_TIMEOUT`].
pub(crate) fn sync_remote_players(
    time: Res<Time>,
    remote: Res<RemotePlayers>,
    mut visuals: ResMut<RemotePlayerVisuals>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
    mut markers: Query<(Entity, &RemotePlayerMarker, &mut Transform)>,
) {
    let now = time.elapsed_secs_f64();
    let live: HashMap<&str, &RemotePlayerState> = live_remote_players(&remote, now).collect();
    let mesh = visuals
        .mesh
        .get_or_insert_with(|| {
            meshes.add(Capsule3d::new(REMOTE_CAPSULE_RADIUS, REMOTE_CAPSULE_LENGTH))
        })
        .clone();

    let mut tracked: Vec<&str> = Vec::with_capacity(live.len());
    for (entity, marker, mut transform) in &mut markers {
        match live.get(marker.id.as_str()) {
            Some(state) => {
                let scale = state.pose.body_scale();
                transform.translation = remote_capsule_center_scaled(state.position, scale);
                transform.rotation = Quat::from_rotation_y(state.yaw);
                transform.scale = Vec3::new(1.0, scale, 1.0);
                tracked.push(marker.id.as_str());
            }
            None => commands.entity(entity).despawn(),
        }
    }

    for (id, state) in &live {
        let id = *id;
        if tracked.contains(&id) {
            continue;
        }
        let index = remote_color_index(id);
        let material = match visuals.materials.get(&index) {
            Some(handle) => handle.clone(),
            None => {
                let [r, g, b] = REMOTE_PLAYER_COLORS[usize::from(index)];
                let handle = materials.add(StandardMaterial {
                    base_color: Color::srgb_u8(r, g, b),
                    perceptual_roughness: 0.6,
                    ..default()
                });
                visuals.materials.insert(index, handle.clone());
                handle
            }
        };
        let scale = state.pose.body_scale();
        commands.spawn((
            RemotePlayerMarker { id: id.to_owned() },
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(remote_capsule_center_scaled(state.position, scale))
                .with_rotation(Quat::from_rotation_y(state.yaw))
                .with_scale(Vec3::new(1.0, scale, 1.0)),
        ));
    }
}

/// Fresh poses only: stale entries stop being drawn.
pub(crate) fn live_remote_players(
    remote: &RemotePlayers,
    now: f64,
) -> impl Iterator<Item = (&str, &RemotePlayerState)> {
    remote
        .players
        .iter()
        .filter(move |(_, state)| now - state.last_seen <= REMOTE_PLAYER_TIMEOUT)
        .map(|(id, state)| (id.as_str(), state))
}

/// Feet position → capsule centre (the capsule stands on the feet position).
pub(crate) fn remote_capsule_center(position: [f32; 3]) -> Vec3 {
    remote_capsule_center_scaled(position, 1.0)
}

/// Feet position → capsule centre for a vertically scaled capsule, keeping the
/// bottom at the feet position.
pub(crate) fn remote_capsule_center_scaled(position: [f32; 3], y_scale: f32) -> Vec3 {
    Vec3::new(
        position[0],
        position[1] + REMOTE_CAPSULE_CENTER * y_scale,
        position[2],
    )
}

#[cfg(test)]
mod remote_player_tests {
    use super::*;

    fn pose(id: &str, position: [f32; 3]) -> network::PlayerPose {
        network::PlayerPose {
            id: id.to_owned(),
            position,
            yaw: 0.0,
            motion: Some(crate::pose::pack_motion(Pose::Stand, 0.0, false, true, 0.0)),
        }
    }

    #[test]
    fn remembers_other_players_and_skips_self() {
        let mut remote = RemotePlayers {
            self_id: "me".to_owned(),
            ..default()
        };
        remember_poses(
            &mut remote,
            &[pose("me", [1.0, 65.0, 1.0]), pose("you", [2.0, 65.0, 3.0])],
            10.0,
        );
        assert!(!remote.players.contains_key("me"));
        assert_eq!(remote.players["you"].position, [2.0, 65.0, 3.0]);
        assert_eq!(remote.players["you"].last_seen, 10.0);

        // A newer pose replaces the entry in place.
        remember_poses(&mut remote, &[pose("you", [4.0, 66.0, 5.0])], 12.5);
        assert_eq!(remote.players.len(), 1);
        assert_eq!(remote.players["you"].position, [4.0, 66.0, 5.0]);
        assert_eq!(remote.players["you"].last_seen, 12.5);
    }

    #[test]
    fn color_index_is_stable_and_in_range() {
        assert_eq!(
            remote_color_index("eed1cd235b5fd2ad93d148ea7a4fbeb1"),
            remote_color_index("eed1cd235b5fd2ad93d148ea7a4fbeb1")
        );
        for id in [
            "",
            "a",
            "qwen",
            "hayattgd",
            "26c0c261a2074ae471c21e7714e5f8a1",
        ] {
            assert!(usize::from(remote_color_index(id)) < REMOTE_PLAYER_COLORS.len());
        }
        assert_ne!(remote_color_index("qwen"), remote_color_index("hayattgd"));
    }

    #[test]
    fn stale_poses_stop_being_drawn() {
        let mut remote = RemotePlayers::default();
        remember_poses(&mut remote, &[pose("you", [1.0, 65.0, 1.0])], 100.0);
        assert_eq!(live_remote_players(&remote, 100.0).count(), 1);
        assert_eq!(
            live_remote_players(&remote, 100.0 + REMOTE_PLAYER_TIMEOUT).count(),
            1
        );
        assert_eq!(
            live_remote_players(&remote, 100.0 + REMOTE_PLAYER_TIMEOUT + 0.1).count(),
            0
        );
    }

    /// Drives the ECS half of the feature: spawn, update, expire.
    #[test]
    fn sync_spawns_updates_and_despawns_markers() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<Mesh>();
        app.init_asset::<StandardMaterial>();
        app.init_resource::<RemotePlayers>();
        app.init_resource::<RemotePlayerVisuals>();
        app.add_systems(Update, sync_remote_players);

        let now = app.world().resource::<Time>().elapsed_secs_f64();
        app.world_mut()
            .resource_mut::<RemotePlayers>()
            .players
            .insert(
                "you".to_owned(),
                RemotePlayerState {
                    position: [3.0, 65.0, 4.0],
                    yaw: 0.5,
                    pose: Pose::Stand,
                    last_seen: now,
                },
            );
        app.update();

        let world = app.world_mut();
        let mut query = world.query::<(&RemotePlayerMarker, &Transform)>();
        let markers: Vec<(String, Vec3)> = query
            .iter(world)
            .map(|(marker, transform)| (marker.id.clone(), transform.translation))
            .collect();
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].0, "you");
        assert!((markers[0].1.x - 3.0).abs() < 1e-6);
        assert!((markers[0].1.y - (65.0 + REMOTE_CAPSULE_CENTER)).abs() < 1e-3);

        // A pose that stops arriving is removed instead of freezing on screen.
        app.world_mut()
            .resource_mut::<RemotePlayers>()
            .players
            .get_mut("you")
            .unwrap()
            .last_seen = now - REMOTE_PLAYER_TIMEOUT - 1.0;
        app.update();
        let world = app.world_mut();
        let mut query = world.query::<&RemotePlayerMarker>();
        assert_eq!(query.iter(world).count(), 0);
    }

    #[test]
    fn capsule_stands_on_the_feet_position() {
        let center = remote_capsule_center([1.0, 65.0, 2.0]);
        assert!((center.x - 1.0).abs() < 1e-6);
        assert!((center.z - 2.0).abs() < 1e-6);
        assert!((center.y - (65.0 + REMOTE_CAPSULE_CENTER)).abs() < 1e-3);
        assert!((center.y - 65.9).abs() < 1e-3);

        // A lowered pose keeps the capsule's feet on the ground.
        let crouched = remote_capsule_center_scaled([1.0, 65.0, 2.0], Pose::Crawl.body_scale());
        assert!(
            (crouched.y - (65.0 + REMOTE_CAPSULE_CENTER * Pose::Crawl.body_scale())).abs() < 1e-3
        );
    }

    #[test]
    fn decodes_pose_motions_for_remote_players() {
        let mut remote = RemotePlayers::default();
        let motions = [
            crate::pose::pack_motion(Pose::Sit, 0.0, false, true, 0.0),
            crate::pose::pack_motion(Pose::Crawl, 0.0, false, true, 0.0),
            crate::pose::pack_motion(Pose::Ride, 0.0, false, true, 0.0),
            crate::pose::pack_motion(Pose::Swim, 0.0, false, true, 0.0),
        ];
        let poses: Vec<network::PlayerPose> = motions
            .iter()
            .enumerate()
            .map(|(index, motion)| network::PlayerPose {
                id: format!("p{index}"),
                position: [0.0, 65.0, 0.0],
                yaw: 0.0,
                motion: Some(*motion),
            })
            .collect();
        remember_poses(&mut remote, &poses, 1.0);
        assert_eq!(remote.players["p0"].pose, Pose::Sit);
        assert_eq!(remote.players["p1"].pose, Pose::Crawl);
        assert_eq!(remote.players["p2"].pose, Pose::Ride);
        assert_eq!(remote.players["p3"].pose, Pose::Swim);
    }
}
