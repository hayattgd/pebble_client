use bevy::prelude::*;

use crate::chat::Chat;
use crate::inventory::{self, Inventory};
use crate::player::ClientState;

use super::{InventoryView, SlotGroup, SlotRef};

#[derive(Component)]
pub(crate) struct InventorySlotButton(pub(crate) SlotRef);
#[derive(Component)]
pub(crate) struct ItemHotbarButton(pub(crate) usize);
/// Profile tab: the read-only `progress` inventory, laid out as before.
pub(crate) fn spawn_profile_panel(
    parent: &mut ChildSpawnerCommands<'_>,
    inventory: &Inventory,
    label_font: &TextFont,
    slot_font: &TextFont,
) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            display: Display::Flex,
            column_gap: Val::Px(20.0),
            ..default()
        })
        .with_children(|body| {
            body.spawn(Node {
                width: Val::Percent(55.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|left| {
                spawn_section_label(left, "item hotbar", label_font);
                spawn_hotbar_strip(left, inventory, slot_font);
                spawn_section_label(left, "main", label_font);
                for start in (0..inventory.main.len()).step_by(9) {
                    let end = (start + 9).min(inventory.main.len());
                    spawn_slot_grid(
                        left,
                        SlotGroup::Main,
                        &inventory.main[start..end],
                        start,
                        slot_font,
                    );
                }
            });

            body.spawn(Node {
                width: Val::Percent(42.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|right| {
                spawn_section_label(right, "armor", label_font);
                spawn_slot_grid(right, SlotGroup::Armor, &inventory.armor, 0, slot_font);
                spawn_section_label(right, "containers", label_font);
                for (index, container) in inventory.containers.iter().enumerate() {
                    spawn_section_label(right, &format!("container {}", container.key), label_font);
                    for (row, chunk) in container.slots.chunks(9).enumerate() {
                        spawn_slot_grid(
                            right,
                            SlotGroup::Container(index),
                            chunk,
                            row * 9,
                            slot_font,
                        );
                    }
                }
            });
        });
}

pub(crate) fn spawn_section_label(
    parent: &mut ChildSpawnerCommands<'_>,
    text: &str,
    font: &TextFont,
) {
    parent.spawn((
        Text::new(text),
        font.clone(),
        TextColor(Color::srgba(0.75, 0.8, 0.9, 0.9)),
        Node {
            margin: UiRect {
                top: Val::Px(6.0),
                ..default()
            },
            ..default()
        },
    ));
}

pub(crate) fn spawn_slot_grid(
    parent: &mut ChildSpawnerCommands<'_>,
    group: SlotGroup,
    slots: &[inventory::Stack],
    start: usize,
    font: &TextFont,
) {
    parent
        .spawn(Node {
            display: Display::Flex,
            flex_wrap: FlexWrap::Wrap,
            column_gap: Val::Px(4.0),
            row_gap: Val::Px(4.0),
            ..default()
        })
        .with_children(|grid| {
            for (offset, stack) in slots.iter().enumerate() {
                spawn_grid_slot(
                    grid,
                    SlotRef {
                        group,
                        index: start + offset,
                    },
                    *stack,
                    font,
                );
            }
        });
}

pub(crate) fn spawn_grid_slot(
    parent: &mut ChildSpawnerCommands<'_>,
    slot: SlotRef,
    stack: inventory::Stack,
    font: &TextFont,
) {
    parent
        .spawn((
            Node {
                width: Val::Px(44.0),
                height: Val::Px(44.0),
                border: UiRect::all(Val::Px(2.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(item_color(stack)),
            BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.6)),
            InventorySlotButton(slot),
        ))
        .observe(
            move |_: On<PointerClick>,
                  mut view: ResMut<InventoryView>,
                  state: Res<ClientState>,
                  chat: Res<Chat>| {
                if state.locked || chat.open || !view.open {
                    return;
                }
                view.selected = Some(slot);
                view.held = None;
            },
        )
        .observe(
            move |_: On<PointerOver>, mut view: ResMut<InventoryView>, state: Res<ClientState>| {
                if state.locked || !view.open {
                    return;
                }
                view.hovered = Some(slot);
            },
        )
        .observe(move |_: On<PointerOut>, mut view: ResMut<InventoryView>| {
            if view.hovered == Some(slot) {
                view.hovered = None;
            }
        })
        .with_children(|slot_node| {
            slot_node.spawn((
                Text::new(slot_label(stack)),
                font.clone(),
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.96)),
                Pickable::IGNORE,
            ));
        });
}

pub(crate) fn spawn_hotbar_strip(
    parent: &mut ChildSpawnerCommands<'_>,
    inventory: &Inventory,
    font: &TextFont,
) {
    parent
        .spawn(Node {
            display: Display::Flex,
            column_gap: Val::Px(4.0),
            ..default()
        })
        .with_children(|row| {
            for (index, stack) in inventory.hotbar().iter().enumerate() {
                row.spawn((
                    Node {
                        width: Val::Px(44.0),
                        height: Val::Px(44.0),
                        border: UiRect::all(Val::Px(2.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(item_color(*stack)),
                    BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.6)),
                    ItemHotbarButton(index),
                ))
                .observe(
                    move |_: On<PointerClick>,
                          mut view: ResMut<InventoryView>,
                          state: Res<ClientState>,
                          chat: Res<Chat>| {
                        if state.locked || chat.open || !view.open {
                            return;
                        }
                        view.held = Some(index);
                        view.selected = None;
                    },
                )
                .with_children(|slot| {
                    slot.spawn((
                        Text::new(slot_label(*stack)),
                        font.clone(),
                        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.96)),
                        Pickable::IGNORE,
                    ));
                });
            }
        });
}

pub(crate) fn slot_label(stack: inventory::Stack) -> String {
    if stack.is_empty() {
        String::new()
    } else if stack.count > 1 {
        format!("{}\nx{}", stack.id, stack.count)
    } else {
        stack.id.to_string()
    }
}

/// Stable, readable per-item colour: hsl hue derived from the item id.
pub(crate) fn item_color(stack: inventory::Stack) -> Color {
    if stack.is_empty() {
        return Color::srgba(0.06, 0.07, 0.09, 0.75);
    }
    let hue = (stack.id.wrapping_mul(47) % 360) as f32;
    Color::hsl(hue, 0.45, 0.42)
}

/// Highlight the selected/hovered grid slot and the inspected hotbar item.
pub(crate) fn update_inventory_slots(
    view: Res<InventoryView>,
    mut slots: Query<(&InventorySlotButton, &mut BorderColor), Without<ItemHotbarButton>>,
    mut hotbar: Query<(&ItemHotbarButton, &mut BorderColor), Without<InventorySlotButton>>,
) {
    for (slot, mut border) in &mut slots {
        let color = if view.selected == Some(slot.0) {
            Color::srgb(1.0, 0.82, 0.22)
        } else if view.hovered == Some(slot.0) {
            Color::srgba(1.0, 1.0, 1.0, 0.9)
        } else {
            Color::srgba(0.0, 0.0, 0.0, 0.6)
        };
        *border = BorderColor::all(color);
    }

    for (slot, mut border) in &mut hotbar {
        let marked = view.held == Some(slot.0)
            || view
                .inventory
                .as_ref()
                .is_some_and(|inventory| inventory.selected == slot.0);
        let color = if marked {
            Color::srgb(1.0, 0.82, 0.22)
        } else {
            Color::srgba(0.0, 0.0, 0.0, 0.6)
        };
        *border = BorderColor::all(color);
    }
}
