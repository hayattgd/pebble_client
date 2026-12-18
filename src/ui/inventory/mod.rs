//! Inventory overlay: the creative block tab, the read-only profile tab and
//! drag-and-drop hotbar editing.

mod creative;
mod drag;
mod overlay;
mod profile;
#[cfg(test)]
mod tests;

pub(crate) use creative::update_creative_hotbar_slots;
pub(crate) use drag::{
    block_drag_end, block_drag_start, block_drop, inventory_pointer_out, inventory_pointer_over,
    update_drag_ghost,
};
pub(crate) use overlay::{inventory_input, rebuild_inventory_grid, spawn_ui, update_inventory_ui};
pub(crate) use profile::update_inventory_slots;

use bevy::prelude::*;

use crate::blocks::{self, BlockId};
use crate::inventory::{self, Inventory};

/// Which grid a slot belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotGroup {
    Main,
    Armor,
    /// Index into [`Inventory::containers`].
    Container(usize),
}

/// One addressable stack in the inventory overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SlotRef {
    pub(crate) group: SlotGroup,
    pub(crate) index: usize,
}

/// Which page of the inventory overlay is showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InventoryTab {
    /// Creative block palette plus the editable hotbar.
    #[default]
    Blocks,
    /// Read-only server profile (items, armor, containers).
    Profile,
}

/// Where a drag started, so a drop knows whether to assign or swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragOrigin {
    Palette,
    Hotbar(usize),
}

/// Inventory overlay state. The profile stacks only exist online: they are
/// parsed out of the `progress` profile (`NetEvent::Inventory`) and stay
/// read-only (nothing here uploads `save_progress`). The creative tab edits
/// only this client's hotbar.
#[derive(Resource, Default)]
pub(crate) struct InventoryView {
    pub(crate) open: bool,
    pub(crate) tab: InventoryTab,
    pub(crate) inventory: Option<Inventory>,
    /// The server answered `get_progress` with its `total: 0` sentinel (a new
    /// account with no saved profile yet), as opposed to still waiting.
    pub(crate) profile_empty: bool,
    pub(crate) selected: Option<SlotRef>,
    pub(crate) hovered: Option<SlotRef>,
    /// Inspected item-hotbar index (the profile's `sel` on arrival).
    pub(crate) held: Option<usize>,
    /// Hovered/clicked creative block (detail line).
    pub(crate) hovered_block: Option<BlockId>,
    pub(crate) creative_selected: Option<BlockId>,
    /// Hotbar slot the pointer is over (hover/drop highlight).
    pub(crate) hotbar_hover: Option<usize>,
    /// Block being dragged, plus where the drag started.
    pub(crate) carry: Option<BlockId>,
    pub(crate) drag_origin: Option<DragOrigin>,
    /// Grid entities need rebuilding (inventory arrived, tab changed, …).
    pub(crate) dirty: bool,
}

impl InventoryView {
    /// Abandon an in-progress drag.
    pub(crate) fn cancel_carry(&mut self) {
        self.carry = None;
        self.drag_origin = None;
        self.hotbar_hover = None;
    }

    pub(crate) fn stack(&self, slot: SlotRef) -> Option<inventory::Stack> {
        let inventory = self.inventory.as_ref()?;
        let slots = match slot.group {
            SlotGroup::Main => &inventory.main,
            SlotGroup::Armor => &inventory.armor,
            SlotGroup::Container(index) => &inventory.containers.get(index)?.slots,
        };
        slots.get(slot.index).copied()
    }

    /// Human-readable address and contents for the details line.
    pub(crate) fn describe(&self, slot: SlotRef) -> String {
        let Some(inventory) = &self.inventory else {
            return String::new();
        };
        let where_ = match slot.group {
            SlotGroup::Main => format!("main {}", slot.index + 1),
            SlotGroup::Armor => {
                const NAMES: [&str; 4] = ["head", "chest", "legs", "feet"];
                format!("armor {}", NAMES.get(slot.index).copied().unwrap_or("slot"))
            }
            SlotGroup::Container(index) => match inventory.containers.get(index) {
                Some(container) => format!("container {} slot {}", container.key, slot.index + 1),
                None => "container".to_owned(),
            },
        };

        match self.stack(slot) {
            Some(stack) if !stack.is_empty() => format!(
                "{where_}: #{} x{}  data {}  mat {}  trim {}",
                stack.id,
                stack.count,
                stack.data,
                stack
                    .mat
                    .map_or_else(|| "-".to_owned(), |value| value.to_string()),
                stack
                    .trim
                    .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            ),
            _ => format!("{where_}: empty"),
        }
    }

    pub(crate) fn describe_held(&self) -> Option<String> {
        let inventory = self.inventory.as_ref()?;
        let index = self.held?;
        let stack = inventory.hotbar().get(index).copied().unwrap_or_default();
        Some(format!(
            "hotbar {}: #{} x{}  data {}",
            index + 1,
            stack.id,
            stack.count,
            stack.data
        ))
    }
}

/// UI icon strip + atlas layout.
///
/// `voxel_texture.png` cannot be sampled by the UI: `bevy_voxel_world`
/// reinterprets that image into a 2D array texture. `block_icons.png` is the
/// same vertical strip kept as a plain 2D image (generated alongside it).
#[derive(Resource, Clone)]
pub(crate) struct IconAtlas {
    pub(crate) image: Handle<Image>,
    pub(crate) layout: Handle<TextureAtlasLayout>,
}

impl IconAtlas {
    /// Icon component + fixed-size node for `block`.
    pub(crate) fn node(&self, block: BlockId, size: f32) -> (ImageNode, Node) {
        (
            ImageNode {
                image: self.image.clone(),
                texture_atlas: Some(TextureAtlas {
                    layout: self.layout.clone(),
                    index: icon_index(block),
                }),
                image_mode: NodeImageMode::Stretch,
                ..default()
            },
            Node {
                width: Val::Px(size),
                height: Val::Px(size),
                ..default()
            },
        )
    }
}

/// Canonical icon tile for a block: its side texture (tops of grass/logs
/// differ from the side, and the side reads better at small sizes).
pub(crate) fn icon_index(block: BlockId) -> usize {
    blocks::texture_indices(block)[1] as usize
}

/// All placeable blocks in palette order (skips air).
pub(crate) fn creative_blocks() -> impl Iterator<Item = BlockId> {
    1..blocks::BLOCK_COUNT as BlockId
}

/// Assign `block` to hotbar slot `index` (ignores out-of-range slots).
pub(crate) fn assign_hotbar(hotbar: &mut [BlockId; 9], index: usize, block: BlockId) {
    if let Some(slot) = hotbar.get_mut(index) {
        *slot = block;
    }
}

/// Swap two hotbar slots (ignores out-of-range slots and self-swaps).
pub(crate) fn swap_hotbar(hotbar: &mut [BlockId; 9], a: usize, b: usize) {
    if a != b && a < hotbar.len() && b < hotbar.len() {
        hotbar.swap(a, b);
    }
}

/// Icon child inside a hotbar slot (HUD or creative row); holds the slot index
/// so `update_ui` can swap its atlas tile when the hotbar changes.
#[derive(Component)]
pub(crate) struct HotbarIcon(pub(crate) usize);
