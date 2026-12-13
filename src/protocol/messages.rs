use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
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

    #[serde(rename = "ping")]
    Ping,

    #[serde(rename = "join")]
    Join { realm: Realm },

    #[serde(rename = "list_realms")]
    ListRealms,

    #[serde(rename = "get_progress")]
    GetProgress,

    #[serde(rename = "get_paintings")]
    GetPaintings,

    #[serde(rename = "client_info")]
    ClientInfo {
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },
    // Add more packet types as you discover their fields.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ServerPacket {
    #[serde(rename = "welcome")]
    Welcome {
        version: u32,
        player: Value,
        reconnect: Option<String>,

        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },

    #[serde(rename = "joined")]
    Joined {
        realm: Realm,
        seed: u64,
        terrain: u32,
        revision: u64,
        editable: bool,
    },

    #[serde(rename = "pong")]
    Pong,

    #[serde(rename = "progress")]
    Progress {
        index: u32,
        total: u32,
        data: String,
    },
    // Add more packet types as you discover their fields.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Realm {
    pub kind: String,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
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
            build: 2026121204,
        };

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(value["type"], "hello");
        assert_eq!(value["version"], 4);
        assert_eq!(value["name"], "TestClient");
        assert_eq!(value["build"], 2026121204u64);
    }

    #[test]
    fn serialize_ping() {
        let packet = ClientPacket::Ping;

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(
            value,
            serde_json::json!({
                "type": "ping"
            })
        );
    }

    #[test]
    fn serialize_join() {
        let packet = ClientPacket::Join {
            realm: Realm {
                kind: "home".into(),
                owner: Some("test-player".into()),
            },
        };

        let value = serde_json::to_value(packet).unwrap();

        assert_eq!(value["type"], "join");
        assert_eq!(value["realm"]["kind"], "home");
        assert_eq!(value["realm"]["owner"], "test-player");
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
                assert_eq!(seed, 12345);
                assert_eq!(terrain, 8);
                assert_eq!(revision, 57);
                assert!(editable);
            }
            _ => panic!("Expected Joined packet"),
        }
    }

    #[test]
    fn deserialize_pong() {
        let packet: ServerPacket = serde_json::from_str(r#"{"type":"pong"}"#).unwrap();

        assert!(matches!(packet, ServerPacket::Pong));
    }
}
