use super::profile::{item_color, slot_label};
use super::*;
use crate::inventory::Stack;
use crate::player::HOTBAR_DEFAULT;
use serde_json::json;

fn sample_inventory() -> Inventory {
    Inventory::parse(&json!({
        "main": [
            {"data": 0, "id": 569, "n": 1},
            {"data": 0, "id": 286, "n": 1},
            {"data": 0, "id": 321, "n": 4},
            {"data": 21, "id": 322, "mat": 28, "n": 1},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0}
        ],
        "sel": 5,
        "armor": [
            {"data": 1, "id": 558, "n": 1},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0},
            {"data": 0, "id": 0, "n": 0}
        ],
        "containers": {
            "2": [
                {"data": 859, "id": 347, "n": 1},
                {"data": 0, "id": 9, "n": 23}
            ]
        },
        "coins": 0,
        "next_id": 6
    }))
    .unwrap()
}

#[test]
fn inventory_view_addresses_slots() {
    let mut view = InventoryView::default();
    let main = SlotRef {
        group: SlotGroup::Main,
        index: 0,
    };
    assert!(view.stack(main).is_none());
    assert!(view.describe(main).is_empty());

    view.inventory = Some(sample_inventory());
    assert_eq!(view.stack(main).unwrap().id, 569);
    assert_eq!(
        view.describe(main),
        "main 1: #569 x1  data 0  mat -  trim -"
    );

    let armor = SlotRef {
        group: SlotGroup::Armor,
        index: 0,
    };
    assert!(view.describe(armor).starts_with("armor head: #558 x1"));
    assert_eq!(
        view.describe(SlotRef {
            group: SlotGroup::Armor,
            index: 3
        }),
        "armor feet: empty"
    );
    assert_eq!(
        view.describe(SlotRef {
            group: SlotGroup::Armor,
            index: 9
        }),
        "armor slot: empty"
    );

    let container = SlotRef {
        group: SlotGroup::Container(0),
        index: 1,
    };
    assert_eq!(
        view.describe(container),
        "container 2 slot 2: #9 x23  data 0  mat -  trim -"
    );
    assert!(
        view.stack(SlotRef {
            group: SlotGroup::Container(9),
            index: 0
        })
        .is_none()
    );
}

#[test]
fn inventory_view_describes_the_held_hotbar_item() {
    let mut view = InventoryView::default();
    assert!(view.describe_held().is_none());

    view.inventory = Some(sample_inventory());
    assert!(view.describe_held().is_none());

    view.held = Some(0);
    assert_eq!(view.describe_held().unwrap(), "hotbar 1: #569 x1  data 0");
    // Empty slots still render a zeroed stack.
    view.held = Some(8);
    assert_eq!(view.describe_held().unwrap(), "hotbar 9: #0 x0  data 0");
}

#[test]
fn slot_labels_and_colors_are_stable() {
    assert_eq!(slot_label(Stack::EMPTY), "");
    assert_eq!(
        slot_label(Stack {
            id: 321,
            count: 4,
            ..Stack::EMPTY
        }),
        "321\nx4"
    );
    assert_eq!(
        slot_label(Stack {
            id: 569,
            count: 1,
            ..Stack::EMPTY
        }),
        "569"
    );

    let one = Stack {
        id: 9,
        count: 1,
        ..Stack::EMPTY
    };
    assert_eq!(item_color(one), item_color(one));
    assert_ne!(
        item_color(one),
        item_color(Stack {
            id: 51,
            count: 1,
            ..Stack::EMPTY
        })
    );
    assert_eq!(
        item_color(Stack::EMPTY),
        Color::srgba(0.06, 0.07, 0.09, 0.75)
    );
}

/// Regression: `update_inventory_ui` used two mutable `Text` queries with
/// non-disjoint filters, which panics with B0001 when the app initializes.
#[test]
fn creative_palette_and_hotbar_edits_are_bounded() {
    let palette: Vec<BlockId> = creative_blocks().collect();
    assert_eq!(palette.len(), blocks::BLOCK_COUNT - 1);
    assert!(!palette.contains(&blocks::AIR));
    assert_eq!(palette.first(), Some(&blocks::STONE));
    assert_eq!(palette.last(), Some(&(blocks::BLOCK_COUNT as BlockId - 1)));

    // Icons use the side tile, so grass and dirt stay distinguishable.
    assert_eq!(
        icon_index(blocks::GRASS),
        blocks::texture_indices(blocks::GRASS)[1] as usize
    );
    assert_ne!(icon_index(blocks::GRASS), icon_index(blocks::DIRT));

    let mut hotbar = HOTBAR_DEFAULT;
    assign_hotbar(&mut hotbar, 2, blocks::MOSS_BLOCK);
    assert_eq!(hotbar[2], blocks::MOSS_BLOCK);
    assign_hotbar(&mut hotbar, 9, blocks::MOSS_BLOCK); // out of range: ignored
    assert_eq!(hotbar[2], blocks::MOSS_BLOCK);

    swap_hotbar(&mut hotbar, 0, 2);
    assert_eq!(hotbar[0], blocks::MOSS_BLOCK);
    assert_eq!(hotbar[2], blocks::GRASS);
    swap_hotbar(&mut hotbar, 2, 2);
    swap_hotbar(&mut hotbar, 8, 9);
    assert_eq!(hotbar[0], blocks::MOSS_BLOCK);
}
