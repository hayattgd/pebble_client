use std::collections::BTreeMap;
use std::io::Read;

use flate2::read::GzDecoder;
use serde_json::{Value, json};

use crate::protocol::cells;

use super::{ChatMessage, NetEvent, PlayerPose, RealmBounds, RealmEntry, RosterPlayer};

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
///
/// `motion` is the packed 2026121207 u64 described in [`crate::pose`]; the
/// server relays it verbatim (it never validated it in captures).
pub fn pose_packet(position: [f32; 3], yaw: f32, motion: u64) -> Value {
    json!({
        "type": "pose_motion",
        "position": position,
        "yaw": yaw,
        "motion": motion,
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

/// Outcome of feeding one `progress` page to [`ProgressBuffer`].
pub(crate) enum ProgressOutcome {
    /// More pages are needed before the profile can be decoded.
    Pending,
    /// The server sent the empty-progress sentinel (`index: 0, total: 0,
    /// data: ""`): a new account with no saved profile yet. The official
    /// client logs `Progress: empty sentinel (new account)` and keeps no
    /// profile.
    Empty,
    /// The last page arrived and the gzip stream decoded (or failed to).
    Complete(Result<Value, String>),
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
    /// missing page has arrived, or [`ProgressOutcome::Empty`] for the
    /// `total: 0` sentinel.
    pub(crate) fn push(&mut self, packet: &Value) -> ProgressOutcome {
        let (Some(index), Some(total), Some(data)) = (
            packet["index"].as_u64(),
            packet["total"].as_u64(),
            packet["data"].as_str(),
        ) else {
            return ProgressOutcome::Pending;
        };

        if total == 0 {
            // No pages follow a sentinel; drop any stale partial pages from
            // an earlier request.
            self.pages.clear();
            return ProgressOutcome::Empty;
        }

        self.pages.insert(index, data.to_owned());
        if self.pages.len() as u64 != total
            || (0..total).any(|index| !self.pages.contains_key(&index))
        {
            return ProgressOutcome::Pending;
        }

        let pages = std::mem::take(&mut self.pages);
        ProgressOutcome::Complete(decode_profile(&pages))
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
            realm: realm_kind(&packet["realm"]),
            realm_key: realm_key(&packet["realm"]),
        }),
        "roster" => {
            let players = packet["players"]
                .as_array()?
                .iter()
                .filter_map(|player| {
                    Some(RosterPlayer {
                        id: player["id"].as_str()?.to_owned(),
                        name: player["name"].as_str()?.to_owned(),
                        realm: realm_kind(&player["realm"]),
                        realm_key: realm_key(&player["realm"]),
                    })
                })
                .collect::<Vec<_>>();
            Some(NetEvent::Roster(players))
        }
        // Dimension directory shapes: `realms` carries bare keys,
        // `dimension_directory` / `dimension_entries` carry key + title.
        "realms" => {
            let entries = packet["dimensions"]
                .as_array()?
                .iter()
                .filter_map(|value| {
                    let key = value.as_str()?.to_owned();
                    Some(RealmEntry {
                        title: key.clone(),
                        key,
                    })
                })
                .collect::<Vec<_>>();
            (!entries.is_empty()).then_some(NetEvent::RealmDirectory(entries))
        }
        "dimension_directory" | "dimension_entries" => {
            let entries = packet["dimensions"]
                .as_array()?
                .iter()
                .filter_map(|entry| {
                    let key = entry["key"].as_str()?.to_owned();
                    let title = entry["title"].as_str().unwrap_or(&key).to_owned();
                    Some(RealmEntry { key, title })
                })
                .collect::<Vec<_>>();
            (!entries.is_empty()).then_some(NetEvent::RealmDirectory(entries))
        }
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
        // The server uses several shapes for the same event. The official
        // capture contains `styled_chat`; a live 2026-12-15 probe of this
        // client received the plain `chat` form (no `global`/`look`/`style`)
        // for both foreign messages and the sender's own echo. `supporter_chat`
        // is the styled variant the reference client also accepts, and the
        // type catalog lists a server → client `channel_chat` echo.
        "chat" | "styled_chat" | "supporter_chat" | "channel_chat" => chat_event(packet),
        // Presence and deaths are rendered as ordinary system chat lines, like
        // the reference client does.
        "join_leave" => {
            let name = packet["name"].as_str().unwrap_or("?");
            let verb = if packet["joined"].as_bool().unwrap_or(false) {
                "joined"
            } else {
                "left"
            };
            Some(NetEvent::Notice(format!("{name} {verb} the server")))
        }
        "death_notice" => {
            let text = packet["text"]
                .as_str()
                .or_else(|| packet["message"].as_str())
                .unwrap_or("you died");
            Some(NetEvent::Notice(format!("death: {text}")))
        }
        // `poses` is a full ~20 Hz list of the players in the joined realm;
        // `poses_moving` carries the same `players` plus a parallel `motions`
        // array (u64s, semantics unknown). Empty lists are the common case and
        // are dropped so idle realms do not wake the game 20 times a second.
        "poses" | "poses_moving" => {
            let players = packet["players"].as_array()?;
            if players.is_empty() {
                return None;
            }
            let motions = packet["motions"].as_array();
            let poses: Vec<PlayerPose> = players
                .iter()
                .enumerate()
                .filter_map(|(index, player)| {
                    Some(PlayerPose {
                        id: player["id"].as_str()?.to_owned(),
                        position: bounds.pose_from_wire(position3_f32(&player["position"])?),
                        yaw: player["yaw"].as_f64()? as f32,
                        motion: motions
                            .and_then(|motions| motions.get(index))
                            .and_then(|value| value.as_u64()),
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

/// One chat-shaped packet → either a chat line or a sender-less notice.
///
/// The server omits `from` (or sends an empty name) for its own notices; those
/// used to be dropped because the old code required `from.id` and `from.name`.
fn chat_event(packet: &Value) -> Option<NetEvent> {
    let text = packet["text"].as_str()?.to_owned();
    let from = &packet["from"];
    let from_name = from["name"].as_str().unwrap_or("");
    if from_name.is_empty() {
        return Some(NetEvent::Notice(text));
    }
    Some(NetEvent::Chat(ChatMessage {
        from_id: from["id"].as_str().unwrap_or_default().to_owned(),
        from_name: from_name.to_owned(),
        text,
        global: packet["global"].as_bool().unwrap_or(true),
        friends: packet["friends"].as_bool().unwrap_or(false),
        look: packet["look"].as_u64().unwrap_or(0),
        realm: realm_kind(&from["realm"]),
    }))
}

/// `realm.kind` as a short label (`home`, `hall`, `dimension`).
fn realm_kind(realm: &Value) -> Option<String> {
    realm["kind"].as_str().map(str::to_owned)
}

/// `realm.key` for dimensions or `realm.owner` for homes.
fn realm_key(realm: &Value) -> Option<String> {
    realm["key"]
        .as_str()
        .or_else(|| realm["owner"].as_str())
        .map(str::to_owned)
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
