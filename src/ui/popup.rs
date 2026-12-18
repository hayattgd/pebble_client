//! Modal popups for Lua mods (and future client UI).
//!
//! A popup is a title, a description, a list of elements and a row of action
//! buttons. Element kinds:
//! - `text`: a single-line text input (`id`, `label`, `value`, `placeholder`)
//! - `toggle`: an on/off switch (`id`, `label`, `value`)
//! - `yesno`: a Yes/No boolean selector (`id`, `label`, `value`)
//!
//! Multiple elements can live in one popup via the array. Clicking a button
//! resolves the popup with `PopupResult` (button id + element values); Esc
//! resolves with the button id `"cancel"`, Enter with the first button.

use std::collections::VecDeque;

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::window::{CursorOptions, PrimaryWindow};

use crate::app::{grab_cursor, release_cursor};
use crate::chat::Chat;
use crate::lua::LuaMods;
use crate::player::ClientState;
use crate::ui::inventory::InventoryView;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PopupValue {
    Text(String),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PopupElement {
    Text {
        id: String,
        label: String,
        value: String,
        placeholder: String,
    },
    Toggle {
        id: String,
        label: String,
        value: bool,
    },
    YesNo {
        id: String,
        label: String,
        value: bool,
    },
}

impl PopupElement {
    pub(crate) fn id(&self) -> &str {
        match self {
            PopupElement::Text { id, .. }
            | PopupElement::Toggle { id, .. }
            | PopupElement::YesNo { id, .. } => id,
        }
    }

    pub(crate) fn initial_value(&self) -> PopupValue {
        match self {
            PopupElement::Text { value, .. } => PopupValue::Text(value.clone()),
            PopupElement::Toggle { value, .. } | PopupElement::YesNo { value, .. } => {
                PopupValue::Bool(*value)
            }
        }
    }

    fn is_text(&self) -> bool {
        matches!(self, PopupElement::Text { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopupButton {
    pub(crate) id: String,
    pub(crate) label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopupSpec {
    pub(crate) id: u64,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) elements: Vec<PopupElement>,
    pub(crate) buttons: Vec<PopupButton>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopupResult {
    pub(crate) popup_id: u64,
    pub(crate) button: String,
    pub(crate) values: Vec<(String, PopupValue)>,
}

pub(crate) struct ActivePopup {
    pub(crate) spec: PopupSpec,
    pub(crate) values: Vec<PopupValue>,
    pub(crate) focused_text: Option<usize>,
}

#[derive(Resource, Default)]
pub(crate) struct PopupUi {
    pub(crate) active: Option<ActivePopup>,
    pub(crate) queue: VecDeque<PopupSpec>,
    pub(crate) dirty: bool,
    pub(crate) pending_button: Option<String>,
}

impl PopupUi {
    pub(crate) fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn enqueue(&mut self, spec: PopupSpec) {
        self.queue.push_back(spec);
    }

    fn activate_next(&mut self) {
        if self.active.is_some() {
            return;
        }
        let Some(spec) = self.queue.pop_front() else {
            return;
        };
        let values = spec
            .elements
            .iter()
            .map(PopupElement::initial_value)
            .collect();
        let focused_text = spec.elements.iter().position(PopupElement::is_text);
        self.active = Some(ActivePopup {
            spec,
            values,
            focused_text,
        });
        self.dirty = true;
    }

    fn default_button(&self) -> String {
        self.active
            .as_ref()
            .and_then(|active| active.spec.buttons.first())
            .map(|button| button.id.clone())
            .unwrap_or_else(|| "ok".to_owned())
    }

    fn finish(&mut self, button: String) -> Option<PopupResult> {
        let active = self.active.take()?;
        let values = active
            .spec
            .elements
            .iter()
            .zip(active.values.into_iter())
            .map(|(element, value)| (element.id().to_owned(), value))
            .collect();
        self.dirty = true;
        Some(PopupResult {
            popup_id: active.spec.id,
            button,
            values,
        })
    }

    fn cycle_text_focus(&mut self) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let text_indices: Vec<usize> = active
            .spec
            .elements
            .iter()
            .enumerate()
            .filter(|(_, element)| element.is_text())
            .map(|(index, _)| index)
            .collect();
        if text_indices.is_empty() {
            return;
        }
        let next = match active.focused_text {
            Some(current) => {
                let position = text_indices
                    .iter()
                    .position(|index| *index == current)
                    .map(|position| (position + 1) % text_indices.len())
                    .unwrap_or(0);
                text_indices[position]
            }
            None => text_indices[0],
        };
        active.focused_text = Some(next);
    }
}

#[derive(Component)]
pub(crate) struct PopupRoot;
#[derive(Component)]
pub(crate) struct PopupDynamic;

/// Popup system: tick Lua updates, drain popup requests, handle keyboard and
/// finished results, and rebuild the panel when needed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn popup_system(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    time: Res<Time>,
    mut popup: ResMut<PopupUi>,
    mut mods: NonSendMut<LuaMods>,
    mut chat: ResMut<Chat>,
    mut state: ResMut<ClientState>,
    mut view: ResMut<InventoryView>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
    mut was_open: Local<bool>,
    mut keyboard: MessageReader<KeyboardInput>,
    mut root: Query<(Entity, &mut Node), With<PopupRoot>>,
    dynamic: Query<Entity, With<PopupDynamic>>,
) {
    // Read this frame's keyboard events now, but only apply them if the popup
    // was already open at the start of the frame. Otherwise the Enter that
    // submitted `;command` (opening a popup this frame) would also confirm it.
    let keyboard_events: Vec<KeyboardInput> = keyboard.read().cloned().collect();
    let active_at_start = popup.active.as_ref().map(|active| active.spec.id);

    // Run Lua update(dt) first; it may queue chat or popups.
    for line in mods.tick(time.delta_secs()) {
        chat.push_system(line);
    }
    for spec in mods.take_popups() {
        popup.enqueue(spec);
    }

    if popup.active.is_some() {
        if let Some(button) = popup.pending_button.take() {
            if let Some(result) = popup.finish(button) {
                for line in mods.complete_popup(result) {
                    chat.push_system(line);
                }
            }
        }
    } else {
        popup.pending_button = None;
    }

    popup.activate_next();

    let open = popup.is_open();
    if open != *was_open {
        if open {
            // Modal owns the cursor and dismisses whatever was typing.
            chat.open = false;
            chat.input.clear();
            chat.reset_view();
            view.open = false;
            view.hovered = None;
            release_cursor(&mut cursors, &mut state);
        } else if view.open {
            release_cursor(&mut cursors, &mut state);
        } else {
            grab_cursor(&mut cursors, &mut state);
        }
        *was_open = open;
    }

    // Keyboard input applies only to the popup that was already active at the
    // start of the frame (never to a popup opened by this frame's Enter, nor
    // to the next queued popup if this frame closed the previous one).
    let same_popup = active_at_start.is_some()
        && popup.active.as_ref().map(|active| active.spec.id) == active_at_start;
    if same_popup {
        let mut dirty = false;
        for event in &keyboard_events {
            if !event.state.is_pressed() {
                continue;
            }
            if event.repeat && !matches!(&event.logical_key, Key::Backspace) {
                continue;
            }
            match &event.logical_key {
                Key::Character(text) => {
                    let chars: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if let Some(active) = popup.active.as_mut() {
                        if let Some(index) = active.focused_text {
                            if active
                                .spec
                                .elements
                                .get(index)
                                .is_some_and(PopupElement::is_text)
                            {
                                if let Some(PopupValue::Text(value)) = active.values.get_mut(index)
                                {
                                    value.push_str(&chars);
                                    dirty = true;
                                }
                            }
                        }
                    }
                }
                Key::Space => {
                    if let Some(active) = popup.active.as_mut() {
                        if let Some(index) = active.focused_text {
                            if active
                                .spec
                                .elements
                                .get(index)
                                .is_some_and(PopupElement::is_text)
                            {
                                if let Some(PopupValue::Text(value)) = active.values.get_mut(index)
                                {
                                    value.push(' ');
                                    dirty = true;
                                }
                            }
                        }
                    }
                }
                Key::Backspace => {
                    if let Some(active) = popup.active.as_mut() {
                        if let Some(index) = active.focused_text {
                            if active
                                .spec
                                .elements
                                .get(index)
                                .is_some_and(PopupElement::is_text)
                            {
                                if let Some(PopupValue::Text(value)) = active.values.get_mut(index)
                                {
                                    let _ = value.pop();
                                    dirty = true;
                                }
                            }
                        }
                    }
                }
                Key::Tab => {
                    popup.cycle_text_focus();
                    dirty = true;
                }
                Key::Enter => {
                    popup.pending_button = Some(popup.default_button());
                }
                Key::Escape => {
                    popup.pending_button = Some("cancel".to_owned());
                }
                _ => {}
            }
        }
        if dirty {
            popup.dirty = true;
        }
    }

    if !popup.dirty {
        return;
    }
    let Ok((root_entity, mut root_node)) = root.single_mut() else {
        return;
    };
    popup.dirty = false;
    for entity in &dynamic {
        commands.entity(entity).despawn();
    }

    let Some(active) = popup.active.as_ref() else {
        root_node.display = Display::None;
        return;
    };
    root_node.display = Display::Flex;

    let title_font =
        TextFont::from(asset_server.load("fonts/GoogleSans-Regular.ttf")).with_font_size(22.0);
    let body_font = title_font.clone().with_font_size(14.0);
    let small_font = title_font.clone().with_font_size(12.0);
    let button_font = title_font.clone().with_font_size(15.0);

    let title = active.spec.title.clone();
    let description = active.spec.description.clone();
    let elements = active.spec.elements.clone();
    let values = active.values.clone();
    let buttons = active.spec.buttons.clone();
    let focused = active.focused_text;
    let panel_title = if title.is_empty() {
        "Popup".to_owned()
    } else {
        title
    };

    commands.entity(root_entity).with_children(|parent| {
        parent
            .spawn((
                Node {
                    width: Val::Px(560.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.06, 0.09, 0.98)),
                BorderColor::all(Color::srgba(1.0, 0.82, 0.22, 0.75)),
                PopupDynamic,
            ))
            .with_children(|panel| {
                panel.spawn((
                    Text::new(panel_title),
                    title_font,
                    TextColor(Color::srgb(1.0, 0.92, 0.65)),
                    Pickable::IGNORE,
                ));
                if !description.is_empty() {
                    for line in description.lines() {
                        panel.spawn((
                            Text::new(line.to_owned()),
                            body_font.clone(),
                            TextColor(Color::srgba(0.86, 0.9, 0.96, 0.95)),
                            Pickable::IGNORE,
                        ));
                    }
                }

                for (index, element) in elements.iter().enumerate() {
                    let value = values
                        .get(index)
                        .cloned()
                        .unwrap_or_else(|| PopupValue::Text(String::new()));
                    match element {
                        PopupElement::Text {
                            label, placeholder, ..
                        } => {
                            let is_focused = focused == Some(index);
                            let text_value = match &value {
                                PopupValue::Text(text) => text.clone(),
                                PopupValue::Bool(_) => String::new(),
                            };
                            let shown = if text_value.is_empty() && !is_focused {
                                placeholder.clone()
                            } else if is_focused {
                                format!("{text_value}_")
                            } else {
                                text_value.clone()
                            };
                            let color = if text_value.is_empty() && !is_focused {
                                Color::srgba(0.6, 0.65, 0.75, 0.8)
                            } else {
                                Color::WHITE
                            };
                            panel
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(3.0),
                                    ..default()
                                })
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(label.clone()),
                                        small_font.clone(),
                                        TextColor(Color::srgba(0.75, 0.8, 0.9, 0.9)),
                                        Pickable::IGNORE,
                                    ));
                                    row.spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.95)),
                                        BorderColor::all(if is_focused {
                                            Color::srgb(1.0, 0.82, 0.22)
                                        } else {
                                            Color::srgba(1.0, 1.0, 1.0, 0.25)
                                        }),
                                    ))
                                    .observe(
                                        move |_: On<PointerClick>, mut popup: ResMut<PopupUi>| {
                                            let mut changed = false;
                                            if let Some(active) = popup.active.as_mut() {
                                                active.focused_text = Some(index);
                                                changed = true;
                                            }
                                            if changed {
                                                popup.dirty = true;
                                            }
                                        },
                                    )
                                    .with_children(|input| {
                                        input.spawn((
                                            Text::new(shown),
                                            body_font.clone(),
                                            TextColor(color),
                                            Pickable::IGNORE,
                                        ));
                                    });
                                });
                        }
                        PopupElement::Toggle { label, .. } => {
                            let on = matches!(value, PopupValue::Bool(true));
                            panel
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(10.0),
                                    ..default()
                                })
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(label.clone()),
                                        body_font.clone(),
                                        TextColor(Color::WHITE),
                                        Pickable::IGNORE,
                                    ));
                                    row.spawn((
                                        Node {
                                            width: Val::Px(86.0),
                                            padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                                            border: UiRect::all(Val::Px(1.0)),
                                            justify_content: JustifyContent::Center,
                                            ..default()
                                        },
                                        BackgroundColor(if on {
                                            Color::srgba(0.2, 0.35, 0.25, 0.95)
                                        } else {
                                            Color::srgba(0.12, 0.13, 0.17, 0.95)
                                        }),
                                        BorderColor::all(if on {
                                            Color::srgb(0.45, 1.0, 0.55)
                                        } else {
                                            Color::srgba(1.0, 1.0, 1.0, 0.25)
                                        }),
                                    ))
                                    .observe(
                                        move |_: On<PointerClick>, mut popup: ResMut<PopupUi>| {
                                            let mut changed = false;
                                            if let Some(active) = popup.active.as_mut() {
                                                if let Some(PopupValue::Bool(flag)) =
                                                    active.values.get_mut(index)
                                                {
                                                    *flag = !*flag;
                                                    changed = true;
                                                }
                                            }
                                            if changed {
                                                popup.dirty = true;
                                            }
                                        },
                                    )
                                    .with_children(|button| {
                                        button.spawn((
                                            Text::new(if on { "On" } else { "Off" }),
                                            button_font.clone(),
                                            TextColor(Color::WHITE),
                                            Pickable::IGNORE,
                                        ));
                                    });
                                });
                        }
                        PopupElement::YesNo { label, .. } => {
                            let on = matches!(value, PopupValue::Bool(true));
                            panel
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(10.0),
                                    ..default()
                                })
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(label.clone()),
                                        body_font.clone(),
                                        TextColor(Color::WHITE),
                                        Pickable::IGNORE,
                                    ));
                                    row.spawn(Node {
                                        column_gap: Val::Px(6.0),
                                        ..default()
                                    })
                                    .with_children(|pair| {
                                        for (choice, choice_label, selected) in
                                            [(true, "Yes", on), (false, "No", !on)]
                                        {
                                            pair.spawn((
                                                Node {
                                                    padding: UiRect::axes(
                                                        Val::Px(10.0),
                                                        Val::Px(5.0),
                                                    ),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(if selected {
                                                    Color::srgba(0.22, 0.3, 0.45, 0.95)
                                                } else {
                                                    Color::srgba(0.1, 0.11, 0.15, 0.95)
                                                }),
                                                BorderColor::all(if selected {
                                                    Color::srgb(1.0, 0.82, 0.22)
                                                } else {
                                                    Color::srgba(1.0, 1.0, 1.0, 0.25)
                                                }),
                                            ))
                                            .observe(
                                                move |_: On<PointerClick>,
                                                      mut popup: ResMut<PopupUi>| {
                                                    let mut changed = false;
                                                    if let Some(active) = popup.active.as_mut() {
                                                        if let Some(PopupValue::Bool(flag)) =
                                                            active.values.get_mut(index)
                                                        {
                                                            *flag = choice;
                                                            changed = true;
                                                        }
                                                    }
                                                    if changed {
                                                        popup.dirty = true;
                                                    }
                                                },
                                            )
                                            .with_children(|button| {
                                                button.spawn((
                                                    Text::new(choice_label),
                                                    button_font.clone(),
                                                    TextColor(Color::WHITE),
                                                    Pickable::IGNORE,
                                                ));
                                            });
                                        }
                                    });
                                });
                        }
                    }
                }

                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::FlexEnd,
                        column_gap: Val::Px(8.0),
                        margin: UiRect {
                            top: Val::Px(4.0),
                            ..default()
                        },
                        ..default()
                    })
                    .with_children(|bar| {
                        for button in &buttons {
                            let id = button.id.clone();
                            bar.spawn((
                                Node {
                                    padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.16, 0.2, 0.28, 0.98)),
                                BorderColor::all(Color::srgba(1.0, 0.82, 0.22, 0.7)),
                            ))
                            .observe(move |_: On<PointerClick>, mut popup: ResMut<PopupUi>| {
                                if popup.active.is_some() {
                                    popup.pending_button = Some(id.clone());
                                }
                            })
                            .with_children(|b| {
                                b.spawn((
                                    Text::new(button.label.clone()),
                                    button_font.clone(),
                                    TextColor(Color::WHITE),
                                    Pickable::IGNORE,
                                ));
                            });
                        }
                    });
            });
    });
}

/// Full-screen popup host; created at startup and filled on demand.
pub(crate) fn spawn_ui(commands: &mut Commands) {
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45)),
        PopupRoot,
    ));
}
