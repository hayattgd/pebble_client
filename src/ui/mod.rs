//! HUD and inventory UI.

pub(crate) mod hud;
pub(crate) mod inventory;
pub(crate) mod popup;

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use super::hud::update_ui;
    use super::inventory::{
        InventoryView, update_creative_hotbar_slots, update_drag_ghost, update_inventory_slots,
        update_inventory_ui,
    };
    use crate::chat::{Chat, update_chat_ui};
    use crate::player::{ClientState, Player, TargetBlock};
    use crate::session::{Net, NetStatus, RemotePlayers};
    use crate::survival::Survival;

    /// Regression: `update_inventory_ui` used two mutable `Text` queries with
    /// non-disjoint filters, which panics with B0001 when the app initializes.
    #[test]
    fn ui_systems_initialize_without_query_conflicts() {
        let mut app = App::new();
        app.insert_resource(Chat::default())
            .insert_resource(Net(None))
            .insert_resource(NetStatus::default())
            .insert_resource(InventoryView::default())
            .insert_resource(ClientState::default())
            .insert_resource(Player::new(Vec3::ZERO))
            .insert_resource(TargetBlock::default())
            .insert_resource(RemotePlayers::default())
            .insert_resource(Survival::default())
            .insert_resource(Time::<()>::default())
            .add_systems(
                Update,
                (
                    update_chat_ui,
                    update_inventory_ui,
                    update_inventory_slots,
                    update_creative_hotbar_slots,
                    update_ui,
                    update_drag_ghost,
                ),
            );
        app.update();
    }
}
