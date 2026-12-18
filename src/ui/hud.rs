use bevy::prelude::*;

use crate::blocks;
use crate::chat::Chat;
use crate::player::{ClientState, HOTBAR_DEFAULT, Player, TargetBlock};
use crate::session::{NetStatus, RemotePlayers, live_remote_players};
use crate::survival::{GameMode, MAX_HEALTH, Survival};
use crate::ui::inventory::{HotbarIcon, IconAtlas, InventoryView, icon_index};

#[derive(Component)]
pub(crate) struct DebugText;
#[derive(Component)]
pub(crate) struct SelectedLabel;
#[derive(Component)]
pub(crate) struct HotbarSlot(pub(crate) usize);
/// Block count shown in the corner of a hotbar slot in survival mode.
#[derive(Component)]
pub(crate) struct HotbarCount(pub(crate) usize);
#[derive(Component)]
pub(crate) struct HealthBar;
#[derive(Component)]
pub(crate) struct HealthSegment(pub(crate) usize);
#[derive(Component)]
pub(crate) struct DeathScreen;

pub(crate) fn update_ui(
    player: Res<Player>,
    state: Res<ClientState>,
    target: Res<TargetBlock>,
    time: Res<Time>,
    status: Res<NetStatus>,
    remote: Res<RemotePlayers>,
    view: Res<InventoryView>,
    survival: Res<Survival>,
    mut debug_text: Query<
        &mut Text,
        (
            With<DebugText>,
            Without<SelectedLabel>,
            Without<HotbarCount>,
        ),
    >,
    mut selected_label: Query<
        &mut Text,
        (
            With<SelectedLabel>,
            Without<DebugText>,
            Without<HotbarCount>,
        ),
    >,
    mut counts: Query<(&HotbarCount, &mut Text), (Without<DebugText>, Without<SelectedLabel>)>,
    mut slots: Query<(&HotbarSlot, &mut BorderColor)>,
    mut icons: Query<(&HotbarIcon, &mut ImageNode)>,
    mut health_bar: Query<&mut Node, (With<HealthBar>, Without<DeathScreen>)>,
    mut death_screen: Query<&mut Node, (With<DeathScreen>, Without<HealthBar>)>,
    mut segments: Query<(&HealthSegment, &mut BackgroundColor)>,
) {
    let selected_block = state.hotbar[state.selected];
    let selected_name = blocks::def_of(selected_block).name;
    let survival_mode = survival.mode == GameMode::Survival;
    let selected_count = survival.count(selected_block);

    if let Ok(mut text) = selected_label.single_mut() {
        text.0 = if survival_mode {
            format!("{selected_name} ×{selected_count}")
        } else {
            selected_name.to_string()
        };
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
                 game mode {} | health {:.0}/{:.0}\n\
                 remote players {}\n\
                 target {target}\n\
                 selected {} ({})\n\
                 {net_line}\n\n\
                 WASD move | Space up/jump | Ctrl down | Shift sprint\n\
                 F fly/walk | LMB break | RMB place | 1-9/wheel hotbar\n\
                 [ / ] cycle the selected block through the palette\n\
                 T or ; chat | E inventory | F3 debug | Esc cursor | R respawn\n\
                 ;help for chat commands",
                player.eye().x,
                player.eye().y,
                player.eye().z,
                player.position.x,
                player.position.y,
                player.position.z,
                survival.mode.label(),
                survival.health,
                MAX_HEALTH,
                live_remote_players(&remote, time.elapsed_secs_f64()).count(),
                state.selected + 1,
                selected_name,
            );
        } else {
            text.0 = format!(
                "WASD move | Space up/jump | F fly/walk | LMB break | RMB place | [ ] cycle\n\
                 selected {} ({}) | T chat | E inventory | F3 debug | Esc cursor | R respawn",
                state.selected + 1,
                selected_name
            );
        }
    }

    for (slot, mut border) in &mut slots {
        let color = if view.carry.is_some() && view.hotbar_hover == Some(slot.0) {
            Color::srgb(0.45, 1.0, 0.5)
        } else if slot.0 == state.selected {
            Color::srgb(1.0, 0.82, 0.22)
        } else if view.open && view.hotbar_hover == Some(slot.0) {
            Color::srgba(1.0, 1.0, 1.0, 0.9)
        } else {
            Color::srgba(0.0, 0.0, 0.0, 0.7)
        };
        *border = BorderColor::all(color);
    }

    for (icon, mut image) in &mut icons {
        if let Some(atlas) = image.texture_atlas.as_mut() {
            atlas.index = icon_index(state.hotbar[icon.0]);
        }
    }

    for (count, mut text) in &mut counts {
        text.0 = if survival_mode {
            survival.count(state.hotbar[count.0]).to_string()
        } else {
            String::new()
        };
    }

    if let Ok(mut node) = health_bar.single_mut() {
        node.display = if survival_mode {
            Display::Flex
        } else {
            Display::None
        };
    }
    for (segment, mut background) in &mut segments {
        let full = (segment.0 as f32 + 1.0) * 2.0;
        let half = full - 1.0;
        let color = if survival.health >= full {
            Color::srgb(0.85, 0.12, 0.14)
        } else if survival.health >= half {
            Color::srgb(0.45, 0.07, 0.09)
        } else {
            Color::srgba(0.10, 0.05, 0.06, 0.85)
        };
        *background = BackgroundColor(color);
    }
    if let Ok(mut node) = death_screen.single_mut() {
        node.display = if survival.dead {
            Display::Flex
        } else {
            Display::None
        };
    }
}

pub(crate) fn spawn(
    commands: &mut Commands,
    debug_font: TextFont,
    label_font: TextFont,
    slot_font: TextFont,
    icons: &IconAtlas,
) {
    let death_font = label_font.clone().with_font_size(28.0);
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

            // Death notice (hidden until health reaches zero).
            parent
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Percent(32.0),
                        width: Val::Percent(100.0),
                        display: Display::None,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    DeathScreen,
                ))
                .with_children(|screen| {
                    screen.spawn((
                        Text::new("You died — press R to respawn"),
                        death_font,
                        TextColor(Color::srgb(1.0, 0.35, 0.3)),
                        TextShadow::default(),
                    ));
                });
        });

    // Health hearts (survival only; 10 segments of 2 HP each).
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(84.0),
                display: Display::None,
                column_gap: Val::Px(3.0),
                ..default()
            },
            HealthBar,
        ))
        .with_children(|bar| {
            for index in 0..10 {
                bar.spawn((
                    Node {
                        width: Val::Px(16.0),
                        height: Val::Px(16.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.85, 0.12, 0.14)),
                    BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.8)),
                    HealthSegment(index),
                ));
            }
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
                parent
                    .spawn((
                        Node {
                            width: Val::Px(46.0),
                            height: Val::Px(46.0),
                            border: UiRect::all(Val::Px(2.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.03, 0.04, 0.06, 0.85)),
                        BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.7)),
                        HotbarSlot(index),
                    ))
                    .observe(
                        move |_: On<PointerClick>,
                              mut state: ResMut<ClientState>,
                              chat: Res<Chat>| {
                            if state.locked || chat.open {
                                return;
                            }
                            state.selected = index;
                        },
                    )
                    .with_children(|slot| {
                        let (icon, icon_node) = icons.node(block, 32.0);
                        slot.spawn((icon, icon_node, HotbarIcon(index), Pickable::IGNORE));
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
                            Pickable::IGNORE,
                        ));
                        slot.spawn((
                            Text::new(""),
                            slot_font.clone(),
                            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                            TextShadow {
                                offset: Vec2::splat(1.0),
                                color: Color::srgba(0.0, 0.0, 0.0, 0.9),
                            },
                            Node {
                                position_type: PositionType::Absolute,
                                right: Val::Px(3.0),
                                bottom: Val::Px(0.0),
                                ..default()
                            },
                            HotbarCount(index),
                            Pickable::IGNORE,
                        ));
                    });
            }
        });
}
