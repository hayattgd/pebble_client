//! Chat log, composer, local commands and chat UI.
//!
//! The log is bounded and optionally persisted to `chat_history.log`; the
//! composer supports wheel/PageUp scrolling and Up/Down recall. Local commands
//! use a `;` prefix (this client's command/hack extension); plain text and
//! every `/command` are forwarded to the server as `channel_chat`.

mod commands;
#[cfg(test)]
mod tests;
mod ui;

pub(crate) use ui::{chat_input, spawn_ui, update_chat_ui};

use std::io::Write;
use std::path::PathBuf;

use bevy::prelude::*;

pub(crate) const CHAT_CLOSED_LINES: usize = 9;
pub(crate) const CHAT_OPEN_LINES: usize = 18;
pub(crate) const CHAT_HISTORY_CAPACITY: usize = 2000;
pub(crate) const CHAT_SENT_CAPACITY: usize = 100;
/// Root-level `.log` files are gitignored, so this never lands in the repo.
pub(crate) const CHAT_HISTORY_FILE: &str = "chat_history.log";

/// Which audience a received line belongs to (`channel_chat.global` /
/// `.friends`). Sender-less notices are [`ChatChannel::System`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ChatChannel {
    /// Same-realm chat; no prefix.
    #[default]
    World,
    /// Server-wide channel (`global: true`), which can carry other realms.
    Global,
    /// Friends-only channel.
    Friends,
    /// Local system line or server notice.
    System,
}

impl ChatChannel {
    /// Prefix rendered before the sender name; world/system lines have none.
    fn prefix(self) -> &'static str {
        match self {
            ChatChannel::World | ChatChannel::System => "",
            ChatChannel::Global => "[global] ",
            ChatChannel::Friends => "[friends] ",
        }
    }
}

/// One line in the chat log (`styled_chat`, plain `chat`, a server notice or a
/// local command reply). `from` is empty for system messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChatLine {
    pub(crate) from: String,
    pub(crate) text: String,
    pub(crate) channel: ChatChannel,
    /// `from.realm.kind` when the sender stood somewhere else, e.g. `hall`.
    pub(crate) realm: Option<String>,
}

impl ChatLine {
    pub(crate) fn render(&self) -> String {
        if self.from.is_empty() {
            return self.text.clone();
        }
        let realm = self
            .realm
            .as_ref()
            .map(|realm| format!(" ({realm})"))
            .unwrap_or_default();
        format!(
            "{}{}{realm}: {}",
            self.channel.prefix(),
            self.from,
            self.text
        )
    }
}

/// Chat log and composer. The server echoes our own `channel_chat` lines back
/// as `styled_chat` (or plain `chat`), so the UI never adds a local copy of a
/// sent message.
///
/// History is kept in memory (bounded) and appended to `chat_history.log` so a
/// restart still shows what was said. The composer supports wheel/PageUp
/// scrolling and Up/Down recall of previously sent lines.
#[derive(Resource)]
pub(crate) struct Chat {
    pub(crate) open: bool,
    pub(crate) input: String,
    pub(crate) log: Vec<ChatLine>,
    /// Lines scrolled up from the newest line (0 = following live chat).
    pub(crate) scroll: usize,
    /// Previously submitted lines, oldest first.
    pub(crate) sent: Vec<String>,
    /// Index into `sent` while browsing it with Up/Down.
    pub(crate) recall: Option<usize>,
    /// File new lines are appended to; `None` in tests.
    pub(crate) history_path: Option<PathBuf>,
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            open: false,
            input: String::new(),
            log: Vec::new(),
            scroll: 0,
            sent: Vec::new(),
            recall: None,
            history_path: None,
        }
    }
}

impl Chat {
    /// Build a chat log and preload `path` (plain rendered lines, one per row).
    pub(crate) fn with_history(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut chat = Self {
            history_path: Some(path.clone()),
            ..Self::default()
        };
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                chat.log.push(ChatLine {
                    from: String::new(),
                    text: line.to_owned(),
                    channel: ChatChannel::System,
                    realm: None,
                });
            }
            let overflow = chat.log.len().saturating_sub(CHAT_HISTORY_CAPACITY);
            chat.log.drain(..overflow);
        }
        chat
    }

    /// Append one line, trim the oldest entries and persist it.
    pub(crate) fn push(&mut self, line: ChatLine) {
        if self.log.len() >= CHAT_HISTORY_CAPACITY {
            // Dropping the oldest line shifts the history down, so a scrolled
            // viewport stays anchored without any extra adjustment.
            self.log.remove(0);
        } else if self.scroll > 0 {
            // While reading older messages, keep the viewport anchored instead
            // of jumping to the newest line.
            self.scroll = self.scroll.saturating_add(1);
        }
        self.persist(&line);
        self.log.push(line);
    }

    pub(crate) fn push_system(&mut self, text: impl Into<String>) {
        self.push(ChatLine {
            from: String::new(),
            text: text.into(),
            channel: ChatChannel::System,
            realm: None,
        });
    }

    /// Append the rendered line to the history file, best effort.
    pub(crate) fn persist(&self, line: &ChatLine) {
        let Some(path) = &self.history_path else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{}", line.render());
        }
    }

    /// Clear the visible log and truncate the persisted history.
    pub(crate) fn clear(&mut self) {
        self.log.clear();
        self.scroll = 0;
        self.recall = None;
        if let Some(path) = &self.history_path {
            let _ = std::fs::write(path, "");
        }
    }

    /// Lines to draw, newest at the bottom. Returns `(start, end)`.
    ///
    /// Scrolling is measured from the live bottom; at the oldest line the
    /// window is clamped to the top of the history instead of shrinking to a
    /// single line.
    pub(crate) fn window(&self, height: usize) -> (usize, usize) {
        let len = self.log.len();
        let height = height.min(len);
        let end = len.saturating_sub(self.scroll).max(height);
        (end - height, end)
    }

    pub(crate) fn max_scroll(&self) -> usize {
        self.log.len().saturating_sub(1)
    }

    pub(crate) fn scroll_up(&mut self, lines: usize) {
        self.scroll = (self.scroll + lines).min(self.max_scroll());
    }

    pub(crate) fn scroll_down(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_sub(lines);
    }

    pub(crate) fn reset_view(&mut self) {
        self.scroll = 0;
        self.recall = None;
    }

    /// Remember a submitted line for Up/Down recall.
    pub(crate) fn remember_sent(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.sent.push(text.to_owned());
        if self.sent.len() > CHAT_SENT_CAPACITY {
            self.sent.remove(0);
        }
    }

    pub(crate) fn recall_older(&mut self) {
        if self.sent.is_empty() {
            return;
        }
        let next = match self.recall {
            None => self.sent.len() - 1,
            Some(index) => index.saturating_sub(1),
        };
        self.recall = Some(next);
        self.input = self.sent[next].clone();
    }

    pub(crate) fn recall_newer(&mut self) {
        let Some(index) = self.recall else {
            return;
        };
        if index + 1 < self.sent.len() {
            self.recall = Some(index + 1);
            self.input = self.sent[index + 1].clone();
        } else {
            self.recall = None;
            self.input.clear();
        }
    }
}
