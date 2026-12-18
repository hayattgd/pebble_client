use bevy::ecs::system::SystemParam;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::{CursorOptions, PrimaryWindow};
use bevy_voxel_world::prelude::*;

use crate::app::{grab_cursor, release_cursor};
use crate::lua::LuaMods;
use crate::player::{ClientState, Player};
use crate::session::{Net, RealmDirectory, ServerRoster};
use crate::survival::Survival;
use crate::ui::inventory::InventoryView;
use crate::ui::popup::PopupUi;
use crate::world::{MainWorld, WorldSaveConfig, WorldSeed};
use crate::world_save::WorldEdits;

use super::commands::run_command;
use super::{CHAT_CLOSED_LINES, CHAT_OPEN_LINES, Chat, ChatLine};

#[derive(SystemParam)]
pub(crate) struct ChatContext<'w> {
    pub(crate) seed: Res<'w, WorldSeed>,
    pub(crate) net: Res<'w, Net>,
    pub(crate) directory: Res<'w, RealmDirectory>,
    pub(crate) roster: Res<'w, ServerRoster>,
    pub(crate) save_config: Res<'w, WorldSaveConfig>,
}

#[derive(Component)]
pub(crate) struct ChatRoot;
#[derive(Component)]
pub(crate) struct ChatLogText;
#[derive(Component)]
pub(crate) struct ChatInputText;
#[derive(Component)]
pub(crate) struct ChatHintText;
/// Chat composer and local commands.
///
/// `T` opens an empty line; `;` opens one pre-filled with a semicolon (the
/// local command prefix). The server echoes submitted `channel_chat` lines
/// back as `styled_chat` or plain `chat`, so sending does not add a local
/// copy — only command replies and errors are logged locally.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chat_input(
    mut keyboard: MessageReader<KeyboardInput>,
    mut wheel: MessageReader<MouseWheel>,
    mut chat: ResMut<Chat>,
    mut state: ResMut<ClientState>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
    mut player: ResMut<Player>,
    mut survival: ResMut<Survival>,
    ctx: ChatContext,
    mut mods: NonSendMut<LuaMods>,
    popup: Res<PopupUi>,
    mut view: ResMut<InventoryView>,
    mut world: VoxelWorld<MainWorld>,
    mut edits: ResMut<WorldEdits>,
    mut exit: MessageWriter<AppExit>,
) {
    if popup.is_open() {
        return;
    }

    let mut submitted: Option<String> = None;

    // Wheel scrolls the chat history while the composer is open.
    for event in wheel.read() {
        if !chat.open {
            continue;
        }
        if event.y > 0.0 {
            chat.scroll_up(3);
        } else if event.y < 0.0 {
            chat.scroll_down(3);
        }
    }

    for event in keyboard.read() {
        if !event.state.is_pressed() {
            continue;
        }
        // Key repeat only matters for backspace; everything else is edge-
        // triggered so holding a key doesn't spam characters or reopen chat.
        if event.repeat && !matches!(&event.logical_key, Key::Backspace) {
            continue;
        }

        if !chat.open {
            match &event.logical_key {
                Key::Character(text) if text.eq_ignore_ascii_case("t") => {
                    chat.open = true;
                    chat.input.clear();
                    chat.reset_view();
                    release_cursor(&mut cursors, &mut state);
                }
                Key::Character(text) if text.as_str() == "/" => {
                    chat.open = true;
                    chat.input.clear();
                    chat.input.push('/');
                    chat.reset_view();
                    release_cursor(&mut cursors, &mut state);
                }
                Key::Character(text) if text.as_str() == ";" => {
                    chat.open = true;
                    chat.input.clear();
                    chat.input.push(';');
                    chat.reset_view();
                    release_cursor(&mut cursors, &mut state);
                }
                _ => {}
            }
            continue;
        }

        match &event.logical_key {
            Key::Character(text) => {
                chat.input
                    .extend(text.chars().filter(|ch| !ch.is_control()));
                chat.recall = None;
            }
            Key::Space => {
                chat.input.push(' ');
                chat.recall = None;
            }
            Key::Backspace => {
                chat.input.pop();
                chat.recall = None;
            }
            Key::PageUp => chat.scroll_up(CHAT_OPEN_LINES),
            Key::PageDown => chat.scroll_down(CHAT_OPEN_LINES),
            Key::ArrowUp => chat.recall_older(),
            Key::ArrowDown => chat.recall_newer(),
            Key::Enter => submitted = Some(std::mem::take(&mut chat.input)),
            Key::Escape => {
                chat.open = false;
                chat.input.clear();
                chat.reset_view();
                if view.open {
                    release_cursor(&mut cursors, &mut state);
                } else {
                    grab_cursor(&mut cursors, &mut state);
                }
            }
            _ => {}
        }
    }

    if let Some(input) = submitted {
        chat.remember_sent(&input);
        run_command(
            &input,
            &mut chat,
            &mut view,
            &mut player,
            &mut survival,
            ctx.seed.0,
            &ctx.net,
            &ctx.directory,
            &ctx.roster,
            &mut mods,
            &mut exit,
            &ctx.save_config.default_name,
            &mut world,
            &mut edits,
        );
        chat.open = false;
        chat.reset_view();
        if view.open {
            release_cursor(&mut cursors, &mut state);
        } else {
            grab_cursor(&mut cursors, &mut state);
        }
    }
}

pub(crate) fn update_chat_ui(
    chat: Res<Chat>,
    mut root: Query<&mut Node, With<ChatRoot>>,
    mut log: Query<
        &mut Text,
        (
            With<ChatLogText>,
            Without<ChatInputText>,
            Without<ChatHintText>,
        ),
    >,
    mut input: Query<
        &mut Text,
        (
            With<ChatInputText>,
            Without<ChatLogText>,
            Without<ChatHintText>,
        ),
    >,
    mut hint: Query<
        &mut Text,
        (
            With<ChatHintText>,
            Without<ChatLogText>,
            Without<ChatInputText>,
        ),
    >,
) {
    if let Ok(mut node) = root.single_mut() {
        node.display = if chat.open || !chat.log.is_empty() {
            Display::Flex
        } else {
            Display::None
        };
    }

    let height = if chat.open {
        CHAT_OPEN_LINES
    } else {
        CHAT_CLOSED_LINES
    };
    let (start, end) = chat.window(height);

    if let Ok(mut text) = log.single_mut() {
        text.0 = chat.log[start..end]
            .iter()
            .map(ChatLine::render)
            .collect::<Vec<_>>()
            .join("\n");
    }

    if let Ok(mut text) = input.single_mut() {
        text.0 = if chat.open {
            format!("say> {}_", chat.input)
        } else {
            String::new()
        };
    }

    if let Ok(mut text) = hint.single_mut() {
        text.0 = if chat.open {
            let scrolled = if chat.scroll > 0 {
                format!(" | scrolled back {} lines", chat.scroll)
            } else {
                String::new()
            };
            format!(
                "{} lines in history{scrolled} | wheel/PgUp/PgDn scroll | up/down recall sent | ;help",
                chat.log.len()
            )
        } else {
            String::new()
        };
    }
}

pub(crate) fn spawn_ui(commands: &mut Commands, chat_font: TextFont, hint_font: TextFont) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(150.0),
                width: Val::Px(640.0),
                max_height: Val::Px(430.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            },
            ChatRoot,
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new(""),
                chat_font.clone(),
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                TextShadow {
                    offset: Vec2::splat(1.0),
                    color: Color::srgba(0.0, 0.0, 0.0, 0.9),
                },
                ChatLogText,
            ));
            parent.spawn((
                Text::new(""),
                chat_font,
                TextColor(Color::srgb(1.0, 0.92, 0.6)),
                TextShadow {
                    offset: Vec2::splat(1.0),
                    color: Color::srgba(0.0, 0.0, 0.0, 0.9),
                },
                ChatInputText,
            ));
            parent.spawn((
                Text::new(""),
                hint_font.clone(),
                TextColor(Color::srgba(0.78, 0.84, 0.95, 0.85)),
                TextShadow {
                    offset: Vec2::splat(1.0),
                    color: Color::srgba(0.0, 0.0, 0.0, 0.9),
                },
                ChatHintText,
            ));
        });
}
