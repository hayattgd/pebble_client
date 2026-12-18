use std::fs;
use std::path::PathBuf;

use super::commands::{CommandAction, command_action};
use super::*;
use crate::network::JoinRealm;
use crate::pose::Pose;
use crate::survival::GameMode;

/// Unique per-test history file, cleared before use.
fn history_path(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("pebble_client_{name}_{}.log", std::process::id()));
    let _ = fs::remove_file(&path);
    path
}

#[test]
fn classifies_chat_submissions() {
    assert_eq!(command_action("   "), CommandAction::Empty);
    assert_eq!(command_action(";"), CommandAction::Empty);
    assert_eq!(command_action(";help"), CommandAction::Help);
    assert_eq!(command_action("  ;HELP me  "), CommandAction::Help);
    assert_eq!(command_action(";pos"), CommandAction::Pos);
    assert_eq!(command_action(";seed"), CommandAction::Seed);
    assert_eq!(command_action(";fly"), CommandAction::Fly);
    assert_eq!(command_action(";spawn"), CommandAction::Spawn);
    assert_eq!(command_action(";clear"), CommandAction::ClearChat);
    assert_eq!(command_action(";inv"), CommandAction::Inventory);
    assert_eq!(command_action(";inventory"), CommandAction::Inventory);
    assert_eq!(command_action(";save"), CommandAction::SaveWorld(None));
    assert_eq!(
        command_action("  ;SAVE hall  "),
        CommandAction::SaveWorld(Some("hall".to_owned()))
    );
    assert_eq!(
        command_action(";load hall"),
        CommandAction::LoadWorld(Some("hall".to_owned()))
    );
    assert_eq!(
        command_action(";loadworld home"),
        CommandAction::LoadWorld(Some("home".to_owned()))
    );
    assert_eq!(command_action(";quit"), CommandAction::Quit);
    assert_eq!(command_action(";exit"), CommandAction::Quit);
    assert_eq!(
        command_action(";say hello there"),
        CommandAction::Say("hello there".to_owned())
    );
    // Poses: listing, setting and aliases.
    assert_eq!(command_action(";pose"), CommandAction::Pose(None));
    assert_eq!(
        command_action(";pose SIT"),
        CommandAction::Pose(Some(Pose::Sit))
    );
    assert_eq!(
        command_action(";pose crawl"),
        CommandAction::Pose(Some(Pose::Crawl))
    );
    assert_eq!(
        command_action(";pose off"),
        CommandAction::Pose(Some(Pose::Stand))
    );
    assert_eq!(command_action(";sit"), CommandAction::Pose(Some(Pose::Sit)));
    assert_eq!(
        command_action(";stand"),
        CommandAction::Pose(Some(Pose::Stand))
    );
    assert_eq!(
        command_action(";pose dance"),
        CommandAction::BadPose("dance".to_owned())
    );
    // Plain text and every `/command` are sent to the server as chat.
    assert_eq!(
        command_action("  hello there  "),
        CommandAction::Send("hello there".to_owned())
    );
    assert_eq!(
        command_action("/commands"),
        CommandAction::Send("/commands".to_owned())
    );
    assert_eq!(
        command_action("/help"),
        CommandAction::Send("/help".to_owned())
    );
    assert_eq!(
        command_action("/realm hall"),
        CommandAction::Send("/realm hall".to_owned())
    );
    assert_eq!(
        command_action("/realm"),
        CommandAction::Send("/realm".to_owned())
    );
    assert_eq!(
        command_action("/tp 1 2 3"),
        CommandAction::Send("/tp 1 2 3".to_owned())
    );
    assert_eq!(
        command_action("/dim hall"),
        CommandAction::Send("/dim hall".to_owned())
    );
    assert_eq!(
        command_action("/pose sit"),
        CommandAction::Send("/pose sit".to_owned())
    );
    assert_eq!(
        command_action("/creative"),
        CommandAction::Send("/creative".to_owned())
    );
    assert_eq!(
        command_action("/survival"),
        CommandAction::Send("/survival".to_owned())
    );
    assert_eq!(
        command_action("/give torch 64"),
        CommandAction::Send("/give torch 64".to_owned())
    );
    assert_eq!(
        command_action("/msg qwen hi"),
        CommandAction::Send("/msg qwen hi".to_owned())
    );
    assert_eq!(
        command_action("/clear"),
        CommandAction::Send("/clear".to_owned())
    );
    // Local extensions use `;`.
    assert_eq!(command_action(";commands"), CommandAction::Help);
    assert_eq!(
        command_action(";survival"),
        CommandAction::GameMode(GameMode::Survival)
    );
    assert_eq!(
        command_action(";creative"),
        CommandAction::GameMode(GameMode::Creative)
    );
    assert_eq!(
        command_action(";spectator"),
        CommandAction::Unsupported(";spectator".to_owned())
    );
    assert_eq!(command_action(";list"), CommandAction::List);
    assert_eq!(command_action(";kill"), CommandAction::Kill);
    assert_eq!(command_action(";spawnpoint"), CommandAction::SpawnPoint);
    assert_eq!(
        command_action(";tp 1 2 3"),
        CommandAction::Teleport("1 2 3".to_owned())
    );
    assert_eq!(
        command_action(";say hello"),
        CommandAction::Say("hello".to_owned())
    );
    assert_eq!(command_action(";realm"), CommandAction::Realm(None));
    assert_eq!(
        command_action(";dim hall"),
        CommandAction::JoinRealm(JoinRealm::Hall)
    );
    assert_eq!(
        command_action(";dim home"),
        CommandAction::JoinRealm(JoinRealm::Home)
    );
    assert_eq!(
        command_action(";pose sit"),
        CommandAction::Pose(Some(Pose::Sit))
    );
    assert_eq!(
        command_action(";msg qwen hi"),
        CommandAction::Unsupported(";msg qwen hi".to_owned())
    );
    // Unknown commands stay local instead of reaching the server.
    assert_eq!(
        command_action(";bogus arg"),
        CommandAction::Unknown(";bogus arg".to_owned())
    );
}

#[test]
fn renders_chat_lines() {
    let global = ChatLine {
        from: "qwen".to_owned(),
        text: "hello test".to_owned(),
        channel: ChatChannel::Global,
        realm: None,
    };
    assert_eq!(global.render(), "[global] qwen: hello test");

    let local = ChatLine {
        from: "88Fruits".to_owned(),
        text: "hi".to_owned(),
        channel: ChatChannel::World,
        realm: None,
    };
    assert_eq!(local.render(), "88Fruits: hi");

    // A global line from another realm keeps the channel and tags the realm.
    let cross_realm = ChatLine {
        from: "MillieMoo".to_owned(),
        text: "anyone here?".to_owned(),
        channel: ChatChannel::Global,
        realm: Some("hall".to_owned()),
    };
    assert_eq!(
        cross_realm.render(),
        "[global] MillieMoo (hall): anyone here?"
    );

    let friends = ChatLine {
        from: "ABuREmdet".to_owned(),
        text: "psst".to_owned(),
        channel: ChatChannel::Friends,
        realm: None,
    };
    assert_eq!(friends.render(), "[friends] ABuREmdet: psst");

    let mut chat = Chat::default();
    chat.push_system("fly on");
    assert_eq!(chat.log.len(), 1);
    assert_eq!(chat.log[0].render(), "fly on");
}

#[test]
fn chat_log_keeps_the_newest_lines() {
    let mut chat = Chat::default();
    for index in 0..CHAT_HISTORY_CAPACITY + 20 {
        chat.push_system(format!("line {index}"));
    }
    assert_eq!(chat.log.len(), CHAT_HISTORY_CAPACITY);
    assert_eq!(chat.log.first().unwrap().text, "line 20");
    assert_eq!(
        chat.log.last().unwrap().text,
        format!("line {}", CHAT_HISTORY_CAPACITY + 19)
    );
}

#[test]
fn chat_window_follows_and_scrolls_history() {
    let mut chat = Chat::default();
    for index in 0..30 {
        chat.push_system(format!("line {index}"));
    }

    assert_eq!(chat.window(9), (21, 30));
    chat.scroll_up(5);
    assert_eq!(chat.window(9), (16, 25));
    assert_eq!(chat.window(18), (7, 25));
    chat.scroll_down(3);
    assert_eq!(chat.window(9), (19, 28));
    chat.scroll_down(100);
    assert_eq!(chat.window(9), (21, 30));
}

#[test]
fn chat_scroll_clamps_at_the_oldest_line() {
    let mut chat = Chat::default();
    for index in 0..20 {
        chat.push_system(format!("line {index}"));
    }

    chat.scroll_up(1000);
    assert_eq!(chat.window(9), (0, 9));
    assert_eq!(chat.window(18), (0, 18));
    chat.scroll_down(1000);
    assert_eq!(chat.window(9), (11, 20));
}

#[test]
fn chat_window_handles_short_and_empty_logs() {
    let mut chat = Chat::default();
    assert_eq!(chat.window(9), (0, 0));

    chat.push_system("only line");
    assert_eq!(chat.window(9), (0, 1));
    assert_eq!(chat.window(0), (1, 1));
}

#[test]
fn recalls_sent_lines_with_up_and_down() {
    let mut chat = Chat::default();
    chat.recall_older();
    assert!(chat.input.is_empty());

    chat.remember_sent("hello");
    chat.remember_sent("  ");
    chat.remember_sent(";pos");

    chat.recall_older();
    assert_eq!(chat.input, ";pos");
    chat.recall_older();
    assert_eq!(chat.input, "hello");
    // Older than the first entry stays on the first entry.
    chat.recall_older();
    assert_eq!(chat.input, "hello");

    chat.recall_newer();
    assert_eq!(chat.input, ";pos");
    chat.recall_newer();
    assert_eq!(chat.recall, None);
    assert!(chat.input.is_empty());
    // Newer than the newest entry is a no-op.
    chat.recall_newer();
    assert!(chat.input.is_empty());
}

#[test]
fn appends_and_reloads_chat_history() {
    let path = history_path("roundtrip");
    let mut chat = Chat::with_history(&path);
    chat.push_system("first");
    chat.push(ChatLine {
        from: "qwen".to_owned(),
        text: "hi".to_owned(),
        channel: ChatChannel::World,
        realm: None,
    });

    let saved = fs::read_to_string(&path).unwrap();
    assert_eq!(
        saved.lines().collect::<Vec<_>>(),
        ["first", "qwen: hi"],
        "history file should store rendered lines"
    );

    let reloaded = Chat::with_history(&path);
    assert_eq!(reloaded.log.len(), 2);
    assert!(reloaded.log[0].from.is_empty());
    assert_eq!(reloaded.log[1].render(), "qwen: hi");

    let mut cleared = reloaded;
    cleared.clear();
    assert!(cleared.log.is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "");
    assert!(Chat::with_history(&path).log.is_empty());
    let _ = fs::remove_file(&path);
}

#[test]
fn history_preload_keeps_only_the_newest_lines() {
    let path = history_path("preload");
    let content: String = (0..CHAT_HISTORY_CAPACITY + 5)
        .map(|index| format!("line {index}\n"))
        .collect();
    fs::write(&path, content).unwrap();

    let chat = Chat::with_history(&path);
    assert_eq!(chat.log.len(), CHAT_HISTORY_CAPACITY);
    assert_eq!(chat.log.first().unwrap().text, "line 5");
    assert_eq!(
        chat.log.last().unwrap().text,
        format!("line {}", CHAT_HISTORY_CAPACITY + 4)
    );
    let _ = fs::remove_file(&path);
}
