use bevy::prelude::*;
use bevy::window::{CursorOptions, PrimaryWindow};

use crate::app::{grab_cursor, release_cursor};
use crate::blocks;
use crate::chat::Chat;
use crate::network::NetCommand;
use crate::player::{ClientState, HOTBAR_DEFAULT};
use crate::session::Net;
use crate::ui::popup::PopupUi;

use super::creative::spawn_creative_panel;
use super::drag::{DragGhost, DragGhostIcon};
use super::profile::spawn_profile_panel;
use super::{IconAtlas, InventoryTab, InventoryView};

#[derive(Component)]
pub(crate) struct InventoryRoot;
#[derive(Component)]
pub(crate) struct InventoryHeaderText;
#[derive(Component)]
pub(crate) struct InventoryDetailText;
#[derive(Component)]
pub(crate) struct InventoryGridRoot;
/// Marks a top-level generated grid section; rebuilding despawns these subtrees.
#[derive(Component)]
pub(crate) struct InventoryDynamic;
/// `E` toggles the inventory overlay; opening it refreshes the profile.
pub(crate) fn inventory_input(
    keys: Res<ButtonInput<KeyCode>>,
    chat: Res<Chat>,
    net: Res<Net>,
    popup: Res<PopupUi>,
    mut view: ResMut<InventoryView>,
    mut state: ResMut<ClientState>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if chat.open || popup.is_open() {
        return;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        view.open = !view.open;
        view.dirty = true;
        if view.open {
            release_cursor(&mut cursors, &mut state);
            if let Some(handle) = &net.0 {
                handle.send(NetCommand::RequestProgress);
            }
        } else {
            view.hovered = None;
            view.hovered_block = None;
            view.creative_selected = None;
            view.cancel_carry();
            grab_cursor(&mut cursors, &mut state);
        }
    }
}

/// Rebuild the overlay body when the profile arrives, the tab changes, or the
/// panel reopens.
pub(crate) fn rebuild_inventory_grid(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    icons: Res<IconAtlas>,
    state: Res<ClientState>,
    mut view: ResMut<InventoryView>,
    grid_root: Query<Entity, With<InventoryGridRoot>>,
    dynamic: Query<Entity, With<InventoryDynamic>>,
) {
    if !view.open || !view.dirty {
        return;
    }
    let Ok(root) = grid_root.single() else {
        return;
    };
    for entity in &dynamic {
        commands.entity(entity).despawn();
    }
    view.dirty = false;

    let inventory = view.inventory.clone();
    if let Some(inventory) = &inventory {
        if view.held.is_none() {
            view.held = Some(inventory.selected.min(8));
        }
    }
    let tab = view.tab;

    let font = asset_server.load("fonts/GoogleSans-Regular.ttf");
    let slot_font = TextFont::from(font.clone()).with_font_size(11.0);
    let name_font = TextFont::from(font.clone()).with_font_size(10.0);
    let label_font = TextFont::from(font.clone()).with_font_size(12.0);
    let tab_font = TextFont::from(font).with_font_size(14.0);

    commands.entity(root).with_children(|grid| {
        grid.spawn((
            Node {
                width: Val::Percent(100.0),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            },
            InventoryDynamic,
        ))
        .with_children(|panel| {
            spawn_tab_bar(panel, tab, &tab_font);
            match tab {
                InventoryTab::Blocks => {
                    spawn_creative_panel(panel, &icons, &state, &label_font, &slot_font, &name_font);
                }
                InventoryTab::Profile => match &inventory {
                    Some(inventory) => spawn_profile_panel(panel, inventory, &label_font, &slot_font),
                    None if view.profile_empty => {
                        panel.spawn((
                            Text::new(
                                "the server returned the empty progress sentinel — this account has no saved profile or inventory yet (new account); ;inv re-requests it",
                            ),
                            label_font.clone(),
                            TextColor(Color::srgba(0.9, 0.85, 0.7, 0.9)),
                        ));
                    }
                    None => {
                        panel.spawn((
                            Text::new(
                                "no profile loaded yet — the server sends it after joining; ;inv re-requests it",
                            ),
                            label_font.clone(),
                            TextColor(Color::srgba(0.9, 0.85, 0.7, 0.9)),
                        ));
                    }
                },
            }
        });
    });
}

pub(crate) fn spawn_tab_bar(
    parent: &mut ChildSpawnerCommands<'_>,
    active: InventoryTab,
    font: &TextFont,
) {
    parent
        .spawn(Node {
            display: Display::Flex,
            column_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|bar| {
            for (tab, label) in [
                (InventoryTab::Blocks, "blocks · creative"),
                (InventoryTab::Profile, "profile"),
            ] {
                let selected = tab == active;
                bar.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(if selected {
                        Color::srgba(0.22, 0.26, 0.34, 0.95)
                    } else {
                        Color::srgba(0.07, 0.08, 0.11, 0.9)
                    }),
                    BorderColor::all(if selected {
                        Color::srgb(1.0, 0.82, 0.22)
                    } else {
                        Color::srgba(1.0, 1.0, 1.0, 0.22)
                    }),
                ))
                .observe(
                    move |_: On<PointerClick>, mut view: ResMut<InventoryView>, chat: Res<Chat>| {
                        if !view.open || chat.open || view.tab == tab {
                            return;
                        }
                        view.tab = tab;
                        view.dirty = true;
                        view.hovered = None;
                        view.hovered_block = None;
                    },
                )
                .with_children(|button| {
                    button.spawn((
                        Text::new(label),
                        font.clone(),
                        TextColor(if selected {
                            Color::WHITE
                        } else {
                            Color::srgba(0.8, 0.84, 0.92, 0.9)
                        }),
                        Pickable::IGNORE,
                    ));
                });
            }
        });
}

pub(crate) fn update_inventory_ui(
    net: Res<Net>,
    state: Res<ClientState>,
    view: Res<InventoryView>,
    mut root: Query<&mut Node, With<InventoryRoot>>,
    mut header: Query<&mut Text, (With<InventoryHeaderText>, Without<InventoryDetailText>)>,
    mut detail: Query<&mut Text, (With<InventoryDetailText>, Without<InventoryHeaderText>)>,
) {
    if let Ok(mut node) = root.single_mut() {
        node.display = if view.open {
            Display::Flex
        } else {
            Display::None
        };
    }
    if !view.open {
        return;
    }

    if let Ok(mut text) = header.single_mut() {
        text.0 = match view.tab {
            InventoryTab::Blocks => {
                let blocks = blocks::BLOCK_COUNT - 1;
                match &view.inventory {
                    Some(inventory) => format!(
                        "inventory · creative blocks ({blocks}) · {} profile stacks · E closes",
                        inventory.item_count()
                    ),
                    None => format!("inventory · creative blocks ({blocks}) · E closes"),
                }
            }
            InventoryTab::Profile => match &view.inventory {
                Some(inventory) => format!(
                    "inventory · profile · {} stacks · coins {} · next id {} · profile sel {} · E closes",
                    inventory.item_count(),
                    inventory.coins,
                    inventory.next_id,
                    inventory.selected + 1
                ),
                None if view.profile_empty => {
                    "inventory · profile · empty progress (new account) · E closes".to_string()
                }
                None => "inventory · profile · E closes".to_string(),
            },
        };
    }

    if let Ok(mut text) = detail.single_mut() {
        text.0 = match view.tab {
            InventoryTab::Blocks => {
                if let Some(block) = view.carry {
                    format!(
                        "carrying {} — drop it on a hotbar slot, or into the void to cancel",
                        blocks::def_of(block).name
                    )
                } else if let Some(block) = view.hovered_block.or(view.creative_selected) {
                    format!(
                        "{} (block #{block}, wire state {}) · click assigns to hotbar {} · drag to a slot to assign/swap",
                        blocks::def_of(block).name,
                        blocks::to_pebble_state(block),
                        state.selected + 1
                    )
                } else {
                    "hover a block for details | click assigns to the selected hotbar slot | drag palette → hotbar, or hotbar → hotbar to swap"
                        .to_string()
                }
            }
            InventoryTab::Profile => match &view.inventory {
                Some(_) => {
                    let hovered = view.hovered.map(|slot| view.describe(slot));
                    let selected = view.selected.map(|slot| view.describe(slot));
                    let held = view.describe_held();
                    if let Some(line) = hovered.or(selected) {
                        format!("{line} | click a slot to pin details")
                    } else if let Some(line) = held {
                        line
                    } else {
                        "hover a slot for details | click to pin | item hotbar above main"
                            .to_string()
                    }
                }
                None if view.profile_empty => {
                    "the server returned the empty progress sentinel (new account): no saved inventory yet; ;inv re-requests it."
                        .to_string()
                }
                None => {
                    if net.0.is_some() {
                        "waiting for the progress profile… the server sends it after joining; ;inv re-requests it."
                            .to_string()
                    } else {
                        "offline mode: there is no server profile to read. Run with `--online`."
                            .to_string()
                    }
                }
            },
        };
    }
}

pub(crate) fn spawn_ui(
    commands: &mut Commands,
    header_font: TextFont,
    hint_font: TextFont,
    icons: &IconAtlas,
) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(32.0),
                top: Val::Px(40.0),
                width: Val::Px(920.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.06, 0.94)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.35)),
            InventoryRoot,
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("inventory"),
                header_font,
                TextColor(Color::srgba(1.0, 0.92, 0.65, 0.98)),
                InventoryHeaderText,
            ));
            parent.spawn((
                Text::new(""),
                hint_font,
                TextColor(Color::srgba(0.82, 0.86, 0.95, 0.92)),
                InventoryDetailText,
            ));
            parent.spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                InventoryGridRoot,
            ));
        });

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(44.0),
                height: Val::Px(44.0),
                border: UiRect::all(Val::Px(2.0)),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.08, 0.85)),
            BorderColor::all(Color::srgba(1.0, 0.85, 0.3, 0.9)),
            GlobalZIndex(1000),
            Pickable::IGNORE,
            DragGhost,
        ))
        .with_children(|ghost| {
            let (icon, node) = icons.node(HOTBAR_DEFAULT[0], 34.0);
            ghost.spawn((icon, node, DragGhostIcon, Pickable::IGNORE));
        });
}
