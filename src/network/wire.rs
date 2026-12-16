use std::collections::BTreeMap;
use std::io::Read;

use flate2::read::GzDecoder;
use serde_json::{Value, json};

use crate::protocol::cells;

use super::{ChatMessage, NetEvent, PlayerPose, RealmBounds};

/// Build the `edit_blocks` packet from **wire** coordinates
/// (shape regression-tested against capture).
pub fn edit_packet(realm: &Value, position: [i32; 3], state: u16) -> Value {
    json!({
        "type": "edit_blocks",
        "realm": realm,
        "edits": [{ "position": position, "state": state }],
    })
}

/// Build the `pose_motion` packet from **wire** coordinates.
pub fn pose_packet(position: [f32; 3], yaw: f32) -> Value {
    json!({
        "type": "pose_motion",
        "position": position,
        "yaw": yaw,
        // `motion` is a u64 whose semantics are not reversed; the server has
        // never validated it in captures, so we send 0.
        "motion": 0,
    })
}

/// Avatar id sent in [`chat_packet`] when this client has no look of its own.
///
/// `channel_chat.look` carries the sender's avatar id, which the official
/// client picks itself (it also publishes it via `outfit` and
/// `publish_head_look`). This client has no appearance system, so it sends 0;
/// whether the server tolerates that is the one unverified field (PROTOCOL.md,
/// "Chat").
pub const CHAT_LOOK: u64 = 0;

/// Build a `channel_chat` packet (shape verified against the 2026-12-15
/// capture, build 2026121207).
pub fn chat_packet(text: &str, look: u64) -> Value {
    json!({
        "type": "channel_chat",
        "text": text,
        "global": true,
        "look": look,
    })
}

/// Accumulates `progress` pages until the whole gzip stream is present.
///
/// Pages are base64 slices of one gzip stream and arrive in `index` order, but
/// not necessarily back-to-back with the request (keepalives and other traffic
/// interleave), so the worker has to buffer across reads.
#[derive(Default)]
pub(crate) struct ProgressBuffer {
    pages: BTreeMap<u64, String>,
}

impl ProgressBuffer {
    /// Feed one `progress` packet; returns the decoded profile once the last
    /// missing page has arrived.
    pub(crate) fn push(&mut self, packet: &Value) -> Option<Result<Value, String>> {
        let index = packet["index"].as_u64()?;
        let total = packet["total"].as_u64()?;
        let data = packet["data"].as_str()?;

        self.pages.insert(index, data.to_owned());
        if total == 0 || self.pages.len() as u64 != total {
            return None;
        }
        if (0..total).any(|index| !self.pages.contains_key(&index)) {
            return None;
        }

        let pages = std::mem::take(&mut self.pages);
        Some(decode_profile(&pages))
    }
}

/// Concatenate gzip fragments (one per page) and parse the JSON profile.
fn decode_profile(pages: &BTreeMap<u64, String>) -> Result<Value, String> {
    let mut gzip = Vec::new();
    for page in pages.values() {
        gzip.extend(cells::base64_decode(page)?);
    }

    let mut json = String::new();
    GzDecoder::new(&gzip[..])
        .read_to_string(&mut json)
        .map_err(|err| format!("gunzip failed: {err}"))?;
    serde_json::from_str(&json).map_err(|err| format!("profile is not JSON: {err}"))
}

/// Translate a server packet into a client event. `None` means "ignore".
///
/// Positions are unwrapped from wire space into signed local coordinates
/// using `bounds`.
pub(crate) fn translate(packet: &Value, bounds: RealmBounds) -> Option<NetEvent> {
    match packet["type"].as_str()? {
        // The hall does not carry a `terrain` field (it has no generated
        // terrain), so home-only fields are optional.
        "joined" => Some(NetEvent::Joined {
            terrain: packet["terrain"].as_u64().unwrap_or(0),
            revision: packet["revision"].as_u64()?,
            editable: packet["editable"].as_bool().unwrap_or(false),
        }),
        "block_snapshot_cells" => {
            let decoded = cells::decode_base64(packet["cells"].as_str()?).ok()?;
            Some(NetEvent::Snapshot {
                revision: packet["revision"].as_u64()?,
                cells: decoded
                    .into_iter()
                    .map(|cell| {
                        (
                            bounds.from_wire([cell.x as i32, cell.y as i32, cell.z as i32]),
                            cell.state,
                        )
                    })
                    .collect(),
                complete: packet["complete"].as_bool().unwrap_or(false),
            })
        }
        "blocks_changed" => Some(NetEvent::BlocksChanged {
            revision: packet["revision"].as_u64()?,
            edits: packet["edits"]
                .as_array()?
                .iter()
                .filter_map(|edit| {
                    let position = bounds.from_wire(position3(&edit["position"])?);
                    Some((position, edit["state"].as_u64()? as u16))
                })
                .collect(),
        }),
        // The server uses two shapes for the same event. The official capture
        // only contains `styled_chat`; a live 2026-12-15 probe of this client
        // received the plain `chat` form (no `global`/`look`/`style`) for both
        // foreign messages and the sender's own echo.
        "chat" | "styled_chat" => Some(NetEvent::Chat(ChatMessage {
            from_id: packet["from"]["id"].as_str()?.to_owned(),
            from_name: packet["from"]["name"].as_str()?.to_owned(),
            text: packet["text"].as_str()?.to_owned(),
            global: packet["global"].as_bool().unwrap_or(true),
            look: packet["look"].as_u64().unwrap_or(0),
        })),
        // `poses` is a full ~20 Hz list of the players in the joined realm;
        // `poses_moving` carries the same `players` plus a parallel `motions`
        // array (u64s, semantics unknown). Empty lists are the common case and
        // are dropped so idle realms do not wake the game 20 times a second.
        "poses" | "poses_moving" => {
            let players = packet["players"].as_array()?;
            if players.is_empty() {
                return None;
            }
            let poses: Vec<PlayerPose> = players
                .iter()
                .filter_map(|player| {
                    Some(PlayerPose {
                        id: player["id"].as_str()?.to_owned(),
                        position: bounds.pose_from_wire(position3_f32(&player["position"])?),
                        yaw: player["yaw"].as_f64()? as f32,
                    })
                })
                .collect();
            (!poses.is_empty()).then_some(NetEvent::Poses(poses))
        }
        "name_styles" => Some(NetEvent::NameStyles(
            packet["players"]
                .as_array()?
                .iter()
                .filter_map(|player| {
                    Some((
                        player["id"].as_str()?.to_owned(),
                        player["style"].as_str()?.to_owned(),
                    ))
                })
                .collect(),
        )),
        "error" => Some(NetEvent::Error(
            packet["message"]
                .as_str()
                .unwrap_or("unknown server error")
                .to_owned(),
        )),
        _ => None,
    }
}

fn position3(value: &Value) -> Option<[i32; 3]> {
    let array = value.as_array()?;
    Some([
        array.first()?.as_i64()? as i32,
        array.get(1)?.as_i64()? as i32,
        array.get(2)?.as_i64()? as i32,
    ])
}

fn position3_f32(value: &Value) -> Option<[f32; 3]> {
    let array = value.as_array()?;
    Some([
        array.first()?.as_f64()? as f32,
        array.get(1)?.as_f64()? as f32,
        array.get(2)?.as_f64()? as f32,
    ])
}
