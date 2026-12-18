//! Typed descriptions of the packets this client actually sends or handles.
//!
//! The runtime transport (`network/wire.rs`, `network/worker.rs`,
//! `network/mod.rs`) still builds and parses `serde_json::Value` so new or
//! unusual packet shapes/fields never break deserialization; this module is
//! the typed catalogue of the used wire messages (and serialises client
//! packets in the exact same shapes). `PROTOCOL.md` has the full message
//! inventory of build 2026121207.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `RealmKey` on the wire: `home` carries `owner`, `dimension` carries `key`,
/// `hall` carries neither.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Realm {
    pub kind: String,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// One cell change (`edit_blocks` / `blocks_changed`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub position: [i32; 3],
    pub state: u16,
}

/// One player in a `roster` packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterPlayer {
    pub id: String,
    pub name: String,
    pub realm: Realm,
}

/// One dimension entry in `dimension_directory` / `dimension_entries`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionEntry {
    pub key: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<u32>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<Value>,

    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Sender of a chat line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSender {
    pub id: String,
    pub name: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<Realm>,
}

/// One player in `poses` / `poses_moving`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PosePlayer {
    pub id: String,
    pub position: [f32; 3],
    pub yaw: f32,
}

/// One `name_styles` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameStyle {
    pub id: String,
    pub style: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClientPacket {
    #[serde(rename = "hello")]
    Hello {
        version: u32,
        name: String,
        invite: Option<String>,
        reconnect: Option<String>,
        build: u64,
    },

    #[serde(rename = "list_realms")]
    ListRealms,

    #[serde(rename = "join")]
    Join { realm: Realm },

    #[serde(rename = "leaving")]
    Leaving { why: String },

    #[serde(rename = "ping")]
    Ping { nonce: u64 },

    #[serde(rename = "get_progress")]
    GetProgress,

    #[serde(rename = "get_block_snapshot")]
    GetBlockSnapshot { realm: Realm },

    #[serde(rename = "edit_blocks")]
    EditBlocks { realm: Realm, edits: Vec<Edit> },

    #[serde(rename = "pose_motion")]
    PoseMotion {
        position: [f32; 3],
        yaw: f32,
        motion: u64,
    },

    #[serde(rename = "channel_chat")]
    ChannelChat {
        text: String,
        #[serde(rename = "global")]
        global: bool,
        look: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ServerPacket {
    #[serde(rename = "welcome")]
    Welcome {
        version: u32,
        player: Value,
        reconnect: Option<String>,
        home_seed: Option<u64>,
        home_terrain: Option<u32>,
        mirror: Option<bool>,

        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },

    #[serde(rename = "joined")]
    Joined {
        realm: Realm,
        seed: Option<u64>,
        terrain: Option<u32>,
        revision: u64,
        editable: bool,
    },

    #[serde(rename = "roster")]
    Roster { players: Vec<RosterPlayer> },

    #[serde(rename = "realms")]
    Realms { dimensions: Vec<String> },

    #[serde(rename = "dimension_directory")]
    DimensionDirectory { dimensions: Vec<DimensionEntry> },

    #[serde(rename = "dimension_entries")]
    DimensionEntries {
        request: u32,
        dimensions: Vec<DimensionEntry>,
    },

    #[serde(rename = "block_snapshot_cells")]
    BlockSnapshotCells {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        realm: Option<Realm>,
        revision: u64,
        cells: String,
        complete: bool,
    },

    #[serde(rename = "blocks_changed")]
    BlocksChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        realm: Option<Realm>,
        revision: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        edits: Vec<Edit>,
    },

    /// Plain `chat` form: only `from`, `text` (no `global`/`look`/`style`).
    #[serde(rename = "chat")]
    Chat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ChatSender>,
        text: String,
    },

    #[serde(rename = "styled_chat")]
    StyledChat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ChatSender>,
        text: String,
        #[serde(rename = "global", default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<u64>,
    },

    #[serde(rename = "supporter_chat")]
    SupporterChat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ChatSender>,
        text: String,
        #[serde(rename = "global", default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,

        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },

    /// Server → client `channel_chat` (or echo).
    #[serde(rename = "channel_chat")]
    ChannelChat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ChatSender>,
        text: String,
        #[serde(rename = "global", default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        friends: Option<bool>,
    },

    #[serde(rename = "join_leave")]
    JoinLeave {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        joined: bool,
    },

    #[serde(rename = "death_notice")]
    DeathNotice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },

    #[serde(rename = "poses")]
    Poses { players: Vec<PosePlayer> },

    #[serde(rename = "poses_moving")]
    PosesMoving {
        players: Vec<PosePlayer>,
        #[serde(default)]
        motions: Vec<u64>,
    },

    #[serde(rename = "name_styles")]
    NameStyles { players: Vec<NameStyle> },

    #[serde(rename = "progress")]
    Progress {
        index: u32,
        total: u32,
        data: String,
    },

    #[serde(rename = "pong")]
    Pong {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nonce: Option<u64>,
    },

    #[serde(rename = "error")]
    Error { message: String },

    #[serde(rename = "update_required")]
    UpdateRequired {
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialize_hello() {
        let packet = ClientPacket::Hello {
            version: 4,
            name: "TestClient".into(),
            invite: None,
            reconnect: None,
            build: 2026121602,
        };

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(value["type"], "hello");
        assert_eq!(value["version"], 4);
        assert_eq!(value["name"], "TestClient");
        assert_eq!(value["build"], 2026121602u64);
    }

    #[test]
    fn serialize_ping() {
        let packet = ClientPacket::Ping { nonce: 42 };

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(
            value,
            serde_json::json!({
                "type": "ping",
                "nonce": 42
            })
        );
    }

    #[test]
    fn serialize_join() {
        let packet = ClientPacket::Join {
            realm: Realm {
                kind: "home".into(),
                owner: Some("test-player".into()),
                key: None,
            },
        };

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(value["type"], "join");
        assert_eq!(value["realm"]["kind"], "home");
        assert_eq!(value["realm"]["owner"], "test-player");
        assert!(value["realm"].get("key").is_none());
    }

    #[test]
    fn serialize_used_client_packets() {
        let realm = Realm {
            kind: "dimension".into(),
            owner: None,
            key: Some("book-b3e62fcee630135a".into()),
        };
        let snapshot = ClientPacket::GetBlockSnapshot {
            realm: realm.clone(),
        };
        assert_eq!(
            serde_json::to_value(snapshot).unwrap(),
            serde_json::json!({
                "type": "get_block_snapshot",
                "realm": {"kind": "dimension", "key": "book-b3e62fcee630135a"}
            })
        );

        let edit = ClientPacket::EditBlocks {
            realm: realm.clone(),
            edits: vec![Edit {
                position: [62, 67, 158],
                state: 3206,
            }],
        };
        assert_eq!(
            serde_json::to_value(edit).unwrap(),
            serde_json::json!({
                "type": "edit_blocks",
                "realm": {"kind": "dimension", "key": "book-b3e62fcee630135a"},
                "edits": [{"position": [62, 67, 158], "state": 3206}]
            })
        );

        let pose = ClientPacket::PoseMotion {
            position: [62.5, 66.0, 158.5],
            yaw: 1.25,
            motion: 7,
        };
        assert_eq!(
            serde_json::to_value(pose).unwrap(),
            serde_json::json!({
                "type": "pose_motion",
                "position": [62.5, 66.0, 158.5],
                "yaw": 1.25,
                "motion": 7u64
            })
        );

        let chat = ClientPacket::ChannelChat {
            text: "/commands".into(),
            global: true,
            look: 0,
        };
        assert_eq!(
            serde_json::to_value(chat).unwrap(),
            serde_json::json!({
                "type": "channel_chat",
                "text": "/commands",
                "global": true,
                "look": 0
            })
        );
    }

    #[test]
    fn deserialize_joined() {
        let json = serde_json::json!({
            "type": "joined",
            "realm": {
                "kind": "home",
                "owner": "test-player"
            },
            "seed": 12345,
            "terrain": 8,
            "revision": 57,
            "editable": true
        });

        let packet: ServerPacket = serde_json::from_value(json).unwrap();

        match packet {
            ServerPacket::Joined {
                realm,
                seed,
                terrain,
                revision,
                editable,
            } => {
                assert_eq!(realm.kind, "home");
                assert_eq!(realm.owner.as_deref(), Some("test-player"));
                assert_eq!(seed, Some(12345));
                assert_eq!(terrain, Some(8));
                assert_eq!(revision, 57);
                assert!(editable);
            }
            _ => panic!("Expected Joined packet"),
        }
    }

    #[test]
    fn deserialize_used_server_packets() {
        let roster: ServerPacket = serde_json::from_value(serde_json::json!({
            "type": "roster",
            "players": [
                {"id": "a", "name": "qwen", "realm": {"kind": "hall"}}
            ]
        }))
        .unwrap();
        match roster {
            ServerPacket::Roster { players } => {
                assert_eq!(players.len(), 1);
                assert_eq!(players[0].name, "qwen");
                assert_eq!(players[0].realm.kind, "hall");
            }
            _ => panic!("Expected Roster packet"),
        }

        let chat: ServerPacket = serde_json::from_value(serde_json::json!({
            "type": "styled_chat",
            "from": {"id": "a", "name": "qwen", "realm": {"kind": "hall"}},
            "text": "hi",
            "global": true,
            "look": 7
        }))
        .unwrap();
        match chat {
            ServerPacket::StyledChat {
                from, text, global, ..
            } => {
                assert_eq!(from.unwrap().name, "qwen");
                assert_eq!(text, "hi");
                assert_eq!(global, Some(true));
            }
            _ => panic!("Expected StyledChat packet"),
        }

        let poses: ServerPacket = serde_json::from_value(serde_json::json!({
            "type": "poses_moving",
            "players": [{"id": "a", "position": [1.5, 65.0, 2.5], "yaw": 0.5}],
            "motions": [9]
        }))
        .unwrap();
        match poses {
            ServerPacket::PosesMoving { players, motions } => {
                assert_eq!(players.len(), 1);
                assert_eq!(motions, vec![9]);
            }
            _ => panic!("Expected PosesMoving packet"),
        }

        let pong: ServerPacket = serde_json::from_str(r#"{"type":"pong","nonce":7}"#).unwrap();
        assert!(matches!(pong, ServerPacket::Pong { nonce: Some(7) }));
        let bare_pong: ServerPacket = serde_json::from_str(r#"{"type":"pong"}"#).unwrap();
        assert!(matches!(bare_pong, ServerPacket::Pong { nonce: None }));
    }
}
