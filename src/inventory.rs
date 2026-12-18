//! Read-only view of the `inventory` section of the `progress` profile.
//!
//! Pebble has no inventory message: the item stacks travel inside the gzipped
//! profile document served by `get_progress` (see PROTOCOL.md, "Inventory").
//! This module parses just that section; nothing here ever uploads a profile.
//!
//! Slot shape follows `SavedStack` (`pebble-re/docs/ITEMS.md` §1): `id`, `n`,
//! `data`, `trim`, `mat`, … with absent optional fields omitted, which is
//! exactly how the captured profiles serialise empty and partial stacks.
//!
//! `id` is a Pebble **item** id, not a wire block state (blocks and items are
//! separate registries — `ITEMS.md` §2.2), and there is no offline numeric
//! id→name table in this repo, so the UI shows raw ids.

use serde_json::Value;

/// One saved stack. `EMPTY` is the wire form of an unused slot
/// (`{"id":0,"n":0,"data":0}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stack {
    pub id: u32,
    pub count: u32,
    /// Opaque per-stack integer (durability/state; semantics unverified).
    pub data: u64,
    pub mat: Option<u64>,
    pub trim: Option<u64>,
}

impl Stack {
    pub const EMPTY: Self = Self {
        id: 0,
        count: 0,
        data: 0,
        mat: None,
        trim: None,
    };

    pub fn is_empty(&self) -> bool {
        self.id == 0 || self.count == 0
    }

    /// Compact label for the panel: `empty` or `#347 x34`.
    ///
    /// The graphical grid renders its own multi-line labels; this is used by
    /// [`Inventory::report`] and the parser tests.
    #[allow(dead_code)]
    pub fn label(&self) -> String {
        if self.is_empty() {
            "empty".to_string()
        } else {
            format!("#{} x{}", self.id, self.count)
        }
    }
}

/// One `containers` entry (`containers: {"2": [...slots...]}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub key: String,
    pub slots: Vec<Stack>,
}

/// The parts of `inventory` this client displays.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inventory {
    /// Saved slots (36 in 1207, 45 in 1602); the first nine are the hotbar row.
    pub main: Vec<Stack>,
    /// Four equipped slots in head/chest/legs/feet order (`ITEMS.md` §3.3).
    pub armor: Vec<Stack>,
    /// `sel`, the selected hotbar index (inferred; see PROTOCOL.md).
    pub selected: usize,
    pub containers: Vec<Container>,
    pub coins: u64,
    pub next_id: u64,
}

impl Inventory {
    /// Parse the `inventory` object out of a whole profile document.
    pub fn from_profile(profile: &Value) -> Option<Self> {
        Self::parse(profile.get("inventory")?)
    }

    /// Parse an `inventory` object. Returns `None` when the value is not an
    /// object, so a malformed profile surfaces as an error instead of an
    /// empty inventory.
    pub fn parse(value: &Value) -> Option<Self> {
        if !value.is_object() {
            return None;
        }

        // Container keys are strings ("2"); sort them numerically so the
        // panel order is stable.
        let mut containers: Vec<Container> = value
            .get("containers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(key, slots)| Container {
                        key: key.clone(),
                        slots: parse_slots(slots),
                    })
                    .collect()
            })
            .unwrap_or_default();
        containers.sort_by_key(|container| container.key.parse::<u32>().unwrap_or(u32::MAX));

        Some(Self {
            main: parse_slots(&value["main"]),
            armor: parse_slots(&value["armor"]),
            selected: value["sel"].as_u64().unwrap_or(0) as usize,
            containers,
            coins: value["coins"].as_u64().unwrap_or(0),
            next_id: value["next_id"].as_u64().unwrap_or(0),
        })
    }

    /// Number of non-empty slots across the main inventory and containers.
    pub fn item_count(&self) -> usize {
        self.main
            .iter()
            .chain(
                self.containers
                    .iter()
                    .flat_map(|container| &container.slots),
            )
            .filter(|stack| !stack.is_empty())
            .count()
    }

    /// The hotbar row (`main[0..9]`), padded with empty stacks.
    pub fn hotbar(&self) -> Vec<Stack> {
        (0..9)
            .map(|index| self.main.get(index).copied().unwrap_or(Stack::EMPTY))
            .collect()
    }

    /// Multi-line textual report. Raw ids only: no name table is available.
    ///
    /// The panel draws the interactive grid instead; this dump stays as a
    /// testable, renderer-free view of the parser.
    #[allow(dead_code)]
    pub fn report(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "inventory: {} stacks, coins {}, next id {}, hotbar {}\n",
            self.item_count(),
            self.coins,
            self.next_id,
            self.selected + 1
        ));

        if !self.armor.is_empty() {
            const SLOTS: [&str; 4] = ["head", "chest", "legs", "feet"];
            let worn: Vec<String> = self
                .armor
                .iter()
                .enumerate()
                .map(|(index, stack)| {
                    format!(
                        "{} {}",
                        SLOTS.get(index).copied().unwrap_or("slot"),
                        stack.label()
                    )
                })
                .collect();
            out.push_str(&format!("armor: {}\n", worn.join(" | ")));
        }

        let hotbar: Vec<String> = self
            .hotbar()
            .iter()
            .enumerate()
            .map(|(index, stack)| format!("[{}] {}", index + 1, stack.label()))
            .collect();
        out.push_str(&format!("hotbar: {}\n", hotbar.join("  ")));

        for (index, stack) in self.main.iter().enumerate().skip(9) {
            out.push_str(&format!("{:>2}: {:<11}", index + 1, stack.label()));
            if index % 4 == 3 {
                out.push('\n');
            } else {
                out.push_str("  ");
            }
        }
        if !out.ends_with('\n') {
            out.push('\n');
        }

        for container in &self.containers {
            let used = container
                .slots
                .iter()
                .filter(|slot| !slot.is_empty())
                .count();
            out.push_str(&format!(
                "container {}: {used}/{} slots used\n",
                container.key,
                container.slots.len()
            ));
            let mut line = String::new();
            for stack in container.slots.iter().filter(|slot| !slot.is_empty()) {
                let label = format!("{} ", stack.label());
                if line.len() + label.len() > 46 {
                    out.push_str(&line);
                    out.push('\n');
                    line.clear();
                }
                line.push_str(&label);
            }
            if !line.is_empty() {
                out.push_str(line.trim_end());
                out.push('\n');
            }
        }

        out.push_str("raw item ids: no name table in this repo (ITEMS.md §4)");
        out
    }
}

fn parse_slots(value: &Value) -> Vec<Stack> {
    value
        .as_array()
        .map(|slots| slots.iter().map(parse_stack).collect())
        .unwrap_or_default()
}

fn parse_stack(value: &Value) -> Stack {
    Stack {
        id: value["id"].as_u64().unwrap_or(0) as u32,
        count: value["n"].as_u64().unwrap_or(0) as u32,
        data: value["data"].as_u64().unwrap_or(0),
        mat: value["mat"].as_u64(),
        trim: value["trim"].as_u64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Trimmed from the 2026-12-15 capture (account `qwen`): the first four
    /// `main` slots, `sel`, one container and the scalar fields.
    fn captured_inventory() -> Value {
        json!({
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
                    {"data": 0, "id": 9, "n": 23},
                    {"data": 887, "id": 347, "n": 1}
                ]
            },
            "coins": 0,
            "next_id": 6
        })
    }

    #[test]
    fn parses_captured_inventory() {
        let inventory = Inventory::parse(&captured_inventory()).unwrap();

        assert_eq!(inventory.main.len(), 9);
        assert_eq!(inventory.selected, 5);
        assert_eq!(inventory.coins, 0);
        assert_eq!(inventory.next_id, 6);
        assert_eq!(
            inventory.main[3],
            Stack {
                id: 322,
                count: 1,
                data: 21,
                mat: Some(28),
                trim: None,
            }
        );
        assert!(inventory.main[4].is_empty());
        assert_eq!(inventory.armor.len(), 4);
        assert_eq!(inventory.armor[0].label(), "#558 x1");
        assert!(inventory.armor[1].is_empty());
        assert_eq!(inventory.containers.len(), 1);
        assert_eq!(inventory.containers[0].key, "2");
        assert_eq!(inventory.containers[0].slots[1].count, 23);
    }

    #[test]
    fn parses_inventory_out_of_a_profile() {
        let profile = json!({ "inventory": captured_inventory(), "arts": [] });
        let inventory = Inventory::from_profile(&profile).unwrap();
        assert_eq!(inventory.item_count(), 7);
        assert!(Inventory::from_profile(&json!({"book": {}})).is_none());
    }

    #[test]
    fn tolerates_missing_sections() {
        let inventory = Inventory::parse(&json!({})).unwrap();
        assert!(inventory.main.is_empty());
        assert!(inventory.containers.is_empty());
        assert_eq!(inventory.hotbar().len(), 9);
        assert!(inventory.hotbar().iter().all(Stack::is_empty));
        assert_eq!(inventory.item_count(), 0);
    }

    #[test]
    fn sorts_containers_numerically() {
        let inventory = Inventory::parse(&json!({
            "containers": {
                "12": [{"id": 1, "n": 1, "data": 0}],
                "2": [{"id": 2, "n": 2, "data": 0}]
            }
        }))
        .unwrap();
        let keys: Vec<&str> = inventory
            .containers
            .iter()
            .map(|container| container.key.as_str())
            .collect();
        assert_eq!(keys, ["2", "12"]);
    }

    #[test]
    fn labels_raw_item_ids() {
        assert_eq!(Stack::EMPTY.label(), "empty");
        assert_eq!(
            Stack {
                id: 347,
                count: 34,
                ..Stack::EMPTY
            }
            .label(),
            "#347 x34"
        );

        let report = Inventory::parse(&captured_inventory()).unwrap().report();
        assert!(report.contains("inventory: 7 stacks, coins 0"));
        assert!(report.contains("#569 x1"));
        assert!(report.contains("hotbar: [1] #569 x1"));
        assert!(report.contains("armor: head #558 x1 | chest empty"));
        assert!(report.contains("container 2: 3/3 slots used"));
    }
}
