use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::player::ClientState;
use crate::ui::hud::HotbarSlot;

use super::creative::{CreativeBlock, CreativeHotbarSlot};
use super::{DragOrigin, InventoryView, assign_hotbar, icon_index, swap_hotbar};

/// Hotbar slot index behind `entity` (the HUD row or the creative row).
pub(crate) fn hotbar_slot_index(
    entity: Entity,
    hud: &Query<&HotbarSlot>,
    creative: &Query<&CreativeHotbarSlot>,
) -> Option<usize> {
    hud.get(entity)
        .map(|slot| slot.0)
        .or_else(|_| creative.get(entity).map(|slot| slot.0))
        .ok()
}

/// Press-and-move on a palette cell or hotbar slot starts a block drag.
pub(crate) fn block_drag_start(
    event: On<PointerDragStart>,
    hud: Query<&HotbarSlot>,
    creative: Query<&CreativeHotbarSlot>,
    palette: Query<&CreativeBlock>,
    state: Res<ClientState>,
    mut view: ResMut<InventoryView>,
) {
    if !view.open {
        return;
    }
    let entity = event.entity;
    if let Some(index) = hotbar_slot_index(entity, &hud, &creative) {
        view.carry = Some(state.hotbar[index]);
        view.drag_origin = Some(DragOrigin::Hotbar(index));
        view.hotbar_hover = Some(index);
    } else if let Ok(block) = palette.get(entity) {
        view.carry = Some(block.0);
        view.drag_origin = Some(DragOrigin::Palette);
        view.hotbar_hover = None;
    }
}

/// A released drag that hit no drop target is cancelled.
pub(crate) fn block_drag_end(_event: On<PointerDragEnd>, mut view: ResMut<InventoryView>) {
    view.cancel_carry();
}

/// Drop the carried block on a hotbar slot: palette drags assign, hotbar drags
/// swap (including dropping a slot back on itself, which is a no-op).
pub(crate) fn block_drop(
    event: On<PointerDragDrop>,
    hud: Query<&HotbarSlot>,
    creative: Query<&CreativeHotbarSlot>,
    mut state: ResMut<ClientState>,
    mut view: ResMut<InventoryView>,
) {
    let Some(block) = view.carry else {
        view.cancel_carry();
        return;
    };
    let origin = view.drag_origin;
    view.cancel_carry();
    let Some(index) = hotbar_slot_index(event.entity, &hud, &creative) else {
        return;
    };
    match origin {
        Some(DragOrigin::Hotbar(from)) => swap_hotbar(&mut state.hotbar, from, index),
        _ => assign_hotbar(&mut state.hotbar, index, block),
    }
}

/// Track what the pointer is over so the detail line and drop targets light up.
pub(crate) fn inventory_pointer_over(
    event: On<PointerOver>,
    hud: Query<&HotbarSlot>,
    creative: Query<&CreativeHotbarSlot>,
    palette: Query<&CreativeBlock>,
    mut view: ResMut<InventoryView>,
) {
    if !view.open {
        return;
    }
    let entity = event.entity;
    if let Some(index) = hotbar_slot_index(entity, &hud, &creative) {
        view.hotbar_hover = Some(index);
    } else if let Ok(block) = palette.get(entity) {
        view.hovered_block = Some(block.0);
    }
}

pub(crate) fn inventory_pointer_out(
    event: On<PointerOut>,
    hud: Query<&HotbarSlot>,
    creative: Query<&CreativeHotbarSlot>,
    palette: Query<&CreativeBlock>,
    mut view: ResMut<InventoryView>,
) {
    let entity = event.entity;
    if let Some(index) = hotbar_slot_index(entity, &hud, &creative) {
        if view.hotbar_hover == Some(index) {
            view.hotbar_hover = None;
        }
    } else if let Ok(block) = palette.get(entity) {
        if view.hovered_block == Some(block.0) {
            view.hovered_block = None;
        }
    }
}

/// Move the floating drag icon with the cursor; hide it when nothing is held.
pub(crate) fn update_drag_ghost(
    view: Res<InventoryView>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut ghost: Query<&mut Node, With<DragGhost>>,
    mut icon: Query<&mut ImageNode, With<DragGhostIcon>>,
) {
    let cursor = if view.carry.is_some() {
        windows.single().ok().and_then(Window::cursor_position)
    } else {
        None
    };
    let Some(cursor) = cursor else {
        for mut node in &mut ghost {
            node.display = Display::None;
        }
        return;
    };

    for mut node in &mut ghost {
        node.display = Display::Flex;
        node.left = Val::Px(cursor.x - 22.0);
        node.top = Val::Px(cursor.y - 22.0);
    }
    if let Some(block) = view.carry {
        for mut image in &mut icon {
            if let Some(atlas) = image.texture_atlas.as_mut() {
                atlas.index = icon_index(block);
            }
        }
    }
}

/// Floating icon that follows the cursor during a drag.
#[derive(Component)]
pub(crate) struct DragGhost;
#[derive(Component)]
pub(crate) struct DragGhostIcon;
