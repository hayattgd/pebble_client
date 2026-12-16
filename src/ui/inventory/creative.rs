use bevy::prelude::*;

use crate::blocks::{self, BlockId};
use crate::chat::Chat;
use crate::player::ClientState;

use super::profile::spawn_section_label;
use super::{HotbarIcon, IconAtlas, InventoryView, assign_hotbar, creative_blocks};

/// Hotbar slot inside the creative inventory tab (mirrors the HUD hotbar).
#[derive(Component)]
pub(crate) struct CreativeHotbarSlot(pub(crate) usize);
/// One block cell in the creative palette.
#[derive(Component)]
pub(crate) struct CreativeBlock(pub(crate) BlockId);
/// Creative tab: the editable hotbar plus every palette block as an icon cell.
pub(crate) fn spawn_creative_panel(
    parent: &mut ChildSpawnerCommands<'_>,
    icons: &IconAtlas,
    state: &ClientState,
    label_font: &TextFont,
    slot_font: &TextFont,
    name_font: &TextFont,
) {
    spawn_section_label(
        parent,
        "hotbar — click a slot to select it · drag a palette block onto a slot to assign · drag slot onto slot to swap",
        label_font,
    );
    parent
        .spawn(Node {
            display: Display::Flex,
            column_gap: Val::Px(4.0),
            ..default()
        })
        .with_children(|row| {
            for (index, block) in state.hotbar.iter().copied().enumerate() {
                row.spawn((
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
                    CreativeHotbarSlot(index),
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut state: ResMut<ClientState>,
                          view: Res<InventoryView>,
                          chat: Res<Chat>| {
                        if !view.open || chat.open {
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
                });
            }
        });

    spawn_section_label(
        parent,
        "palette — click a block to assign it to the selected hotbar slot",
        label_font,
    );
    parent
        .spawn(Node {
            display: Display::Flex,
            flex_wrap: FlexWrap::Wrap,
            column_gap: Val::Px(5.0),
            row_gap: Val::Px(5.0),
            ..default()
        })
        .with_children(|grid| {
            for block in creative_blocks() {
                grid.spawn((
                    Node {
                        width: Val::Px(84.0),
                        height: Val::Px(56.0),
                        border: UiRect::all(Val::Px(2.0)),
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(2.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.1, 0.14, 0.92)),
                    BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.6)),
                    CreativeBlock(block),
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut state: ResMut<ClientState>,
                          mut view: ResMut<InventoryView>,
                          chat: Res<Chat>| {
                        if !view.open || chat.open {
                            return;
                        }
                        let slot = state.selected;
                        assign_hotbar(&mut state.hotbar, slot, block);
                        view.creative_selected = Some(block);
                        view.hovered_block = Some(block);
                    },
                )
                .with_children(|cell| {
                    let (icon, icon_node) = icons.node(block, 32.0);
                    cell.spawn((icon, icon_node, Pickable::IGNORE));
                    cell.spawn((
                        Text::new(blocks::def_of(block).name),
                        name_font.clone(),
                        TextColor(Color::srgba(0.9, 0.92, 0.97, 0.95)),
                        Pickable::IGNORE,
                    ));
                });
            }
        });
}

/// Highlight the creative tab's hotbar row (selected / hovered / drop target).
pub(crate) fn update_creative_hotbar_slots(
    view: Res<InventoryView>,
    state: Res<ClientState>,
    mut slots: Query<(&CreativeHotbarSlot, &mut BorderColor)>,
) {
    for (slot, mut border) in &mut slots {
        let color = if view.carry.is_some() && view.hotbar_hover == Some(slot.0) {
            Color::srgb(0.45, 1.0, 0.5)
        } else if slot.0 == state.selected {
            Color::srgb(1.0, 0.82, 0.22)
        } else if view.hotbar_hover == Some(slot.0) {
            Color::srgba(1.0, 1.0, 1.0, 0.9)
        } else {
            Color::srgba(0.0, 0.0, 0.0, 0.6)
        };
        *border = BorderColor::all(color);
    }
}
