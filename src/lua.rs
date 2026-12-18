//! Lua modding.
//!
//! Every `*.lua` file in `mods/` (or `$PEBBLE_MODS` / `PEBBLE_MODS` path) is
//! loaded into its own Lua state with the small `pebble` API:
//!
//! ```lua
//! pebble.command("hello", function(args)      -- adds a local ;hello command
//!   pebble.chat("hello " .. args)             -- client-side chat line only
//! end)
//!
//! function update(dt)                         -- called every frame, dt in seconds
//!   -- ...
//! end
//! ```
//!
//! `pebble.chat` only appends to the local chat log; nothing is ever sent to
//! the server. `pebble.popup(spec[, callback])` opens a modal popup whose
//! elements array can mix text inputs, toggles and Yes/No selectors, plus an
//! array of buttons. A mod's `update` may be absent. Errors are reported in
//! chat (repeated update errors are rate-limited to changes).
//!
//! Mods can also touch the local player and the connection:
//!
//! ```lua
//! local p = pebble.get_position()        -- {x=, y=, z=} (local coordinates)
//! pebble.set_position(62.5, 67.0, 158.5) -- teleport the local player
//! pebble.set_block(62, 67, 158, "stone") -- edit_blocks (needs --online)
//! pebble.set_block(62, 68, 158, 0)       -- 0 / "air" clears the cell
//! pebble.send_packet('{"type":"ping","nonce":1}') -- raw JSON packet
//! ```
//!
//! `set_position` is applied by [`lua_world_sync`] on the next frame;
//! `set_block` and `send_packet` queue packets for that same system, which
//! sends them through the worker. Both report an error when the client is
//! offline (or, for `set_block`, when the realm is not editable).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bevy::prelude::*;
use mlua::{Function, Lua, RegistryKey, Table, Value};
use serde_json::Value as Json;

use crate::blocks;
use crate::network::NetCommand;
use crate::player::Player;
use crate::session::{Net, NetStatus};
use crate::ui::popup::{PopupButton, PopupElement, PopupResult, PopupSpec, PopupValue};

const BOOTSTRAP: &str = r#"
pebble = pebble or {}
pebble._commands = pebble._commands or {}
pebble._outbox = pebble._outbox or {}

function pebble.command(name, handler)
  if type(name) ~= "string" or type(handler) ~= "function" then
    error("pebble.command(name, function) expected", 2)
  end
  -- allow ";hello" or "hello"
  pebble._commands[name:gsub("^;", ""):lower()] = handler
end

function pebble.chat(text)
  if text == nil then return end
  pebble._outbox[#pebble._outbox + 1] = tostring(text)
end

function pebble.log(text)
  print("[lua] " .. tostring(text))
end

pebble._popup_requests = pebble._popup_requests or {}

function pebble.popup(spec, callback)
  if type(spec) ~= "table" then
    error("pebble.popup(spec[, callback]) expected a table", 2)
  end
  pebble._popup_requests[#pebble._popup_requests + 1] = { spec = spec, callback = callback }
end
"#;

fn lua_error(err: mlua::Error) -> String {
    err.to_string()
}

fn button_id(label: &str) -> String {
    let id: String = label
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if id.is_empty() {
        "button".to_owned()
    } else {
        id
    }
}

fn parse_popup_element(table: &Table, index: usize) -> Result<PopupElement, String> {
    let kind: String = table.get("type").map_err(lua_error)?;
    let id = table
        .get::<Option<String>>("id")
        .map_err(lua_error)?
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| format!("field{}", index + 1));
    let label = table
        .get::<Option<String>>("label")
        .map_err(lua_error)?
        .unwrap_or_else(|| id.clone());
    match kind.to_ascii_lowercase().as_str() {
        "text" | "text_input" | "input" => Ok(PopupElement::Text {
            id,
            label,
            value: table
                .get::<Option<String>>("value")
                .map_err(lua_error)?
                .unwrap_or_default(),
            placeholder: table
                .get::<Option<String>>("placeholder")
                .map_err(lua_error)?
                .unwrap_or_default(),
        }),
        "toggle" => Ok(PopupElement::Toggle {
            id,
            label,
            value: table
                .get::<Option<bool>>("value")
                .map_err(lua_error)?
                .unwrap_or(false),
        }),
        "yesno" => Ok(PopupElement::YesNo {
            id,
            label,
            value: table
                .get::<Option<bool>>("value")
                .map_err(lua_error)?
                .unwrap_or(false),
        }),
        other => Err(format!(
            "unknown popup element type {other:?} (expected text, toggle or yesno)"
        )),
    }
}

fn parse_popup_spec(table: &Table, id: u64) -> Result<PopupSpec, String> {
    let title = table
        .get::<Option<String>>("title")
        .map_err(lua_error)?
        .unwrap_or_default();
    let description = table
        .get::<Option<String>>("description")
        .map_err(lua_error)?
        .or(table.get::<Option<String>>("desc").map_err(lua_error)?)
        .unwrap_or_default();

    let mut elements = Vec::new();
    if let Some(list) = table.get::<Option<Table>>("elements").map_err(lua_error)? {
        for (index, pair) in list.sequence_values::<Table>().enumerate() {
            let element = pair.map_err(lua_error)?;
            elements.push(parse_popup_element(&element, index)?);
        }
    }

    let mut buttons = Vec::new();
    if let Some(list) = table.get::<Option<Table>>("buttons").map_err(lua_error)? {
        for pair in list.sequence_values::<Value>() {
            let value = pair.map_err(lua_error)?;
            match value {
                Value::String(text) => {
                    let label = text.to_string_lossy();
                    buttons.push(PopupButton {
                        id: button_id(&label),
                        label,
                    });
                }
                Value::Table(entry) => {
                    let label = entry
                        .get::<Option<String>>("label")
                        .map_err(lua_error)?
                        .unwrap_or_default();
                    let id = entry
                        .get::<Option<String>>("id")
                        .map_err(lua_error)?
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(|| button_id(&label));
                    buttons.push(PopupButton { id, label });
                }
                _ => return Err("popup buttons must be strings or {id, label} tables".to_owned()),
            }
        }
    }
    if buttons.is_empty() {
        buttons.push(PopupButton {
            id: "ok".to_owned(),
            label: "OK".to_owned(),
        });
    }

    Ok(PopupSpec {
        id,
        title,
        description,
        elements,
        buttons,
    })
}

/// Player/world state shared between the Lua `pebble` API and the game.
///
/// Lua runs on the main thread inside Bevy systems, so a plain `Rc<RefCell<_>>`
/// is enough. [`lua_world_sync`] refreshes it from the real resources every
/// frame and applies the requests Lua queued (`set_position`, `set_block`,
/// `send_packet`).
pub(crate) struct LuaWorld {
    /// Latest local player position (`pebble.get_position`).
    pub(crate) position: Vec3,
    /// A `pebble.set_position` request waiting to be applied.
    pub(crate) pending_position: Option<Vec3>,
    /// Whether an online connection exists (from the `Net` resource).
    pub(crate) online: bool,
    /// Whether the current realm accepts edits (the hall is read-only).
    pub(crate) editable: bool,
    /// Block edits queued by `pebble.set_block` (local coords + wire state).
    pub(crate) edits: Vec<([i32; 3], u16)>,
    /// Raw packets queued by `pebble.send_packet`.
    pub(crate) packets: Vec<Json>,
}

impl Default for LuaWorld {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            pending_position: None,
            online: false,
            editable: true,
            edits: Vec::new(),
            packets: Vec::new(),
        }
    }
}

fn block_id_state(id: i64) -> Result<u16, String> {
    if !(0..blocks::BLOCK_COUNT as i64).contains(&id) {
        return Err(format!(
            "pebble.set_block: block id {id} is outside 0..{}",
            blocks::BLOCK_COUNT - 1
        ));
    }
    Ok(blocks::to_pebble_state(id as blocks::BlockId))
}

/// Resolve a Lua block argument: a palette id (`0..=57`), a block name
/// (`"stone"`, `"oak_planks"`) or `"air"`. Returns the wire `state` to upload.
fn block_state(block: Value) -> Result<u16, String> {
    match block {
        Value::Integer(id) => block_id_state(id),
        Value::Number(number) if number.fract() == 0.0 => block_id_state(number as i64),
        Value::String(name) => {
            let name = name.to_string_lossy();
            blocks::from_name(&name)
                .map(blocks::to_pebble_state)
                .ok_or_else(|| {
                    format!(
                        "pebble.set_block: unknown block {name:?} (use a name like \"stone\" or \"air\", or an id 0..{})",
                        blocks::BLOCK_COUNT - 1
                    )
                })
        }
        other => Err(format!(
            "pebble.set_block: block must be an id or a name, got {}",
            other.type_name()
        )),
    }
}

struct LuaMod {
    name: String,
    lua: Lua,
    last_update_error: Option<String>,
}

impl LuaMod {
    fn new(name: String, path: &Path, world: Rc<RefCell<LuaWorld>>) -> Result<Self, String> {
        let lua = Lua::new();
        lua.load(BOOTSTRAP)
            .set_name("@pebble-bootstrap")
            .exec()
            .map_err(|err| format!("{err}"))?;
        let module = Self {
            name,
            lua,
            last_update_error: None,
        };
        module.install_world_api(world)?;
        let source = std::fs::read_to_string(path)
            .map_err(|err| format!("reading {}: {err}", path.display()))?;
        module
            .lua
            .load(&source)
            .set_name(format!("@{}", path.display()))
            .exec()
            .map_err(|err| format!("{err}"))?;
        Ok(module)
    }

    /// Register the player/world functions on this mod's `pebble` table.
    fn install_world_api(&self, world: Rc<RefCell<LuaWorld>>) -> Result<(), String> {
        let pebble: Table = self.lua.globals().get("pebble").map_err(lua_error)?;

        let shared = world.clone();
        let get_position = self
            .lua
            .create_function(move |lua, ()| {
                let world = shared.borrow();
                let table = lua.create_table()?;
                table.set("x", world.position.x)?;
                table.set("y", world.position.y)?;
                table.set("z", world.position.z)?;
                Ok(table)
            })
            .map_err(lua_error)?;
        pebble
            .set("get_position", get_position)
            .map_err(lua_error)?;

        let shared = world.clone();
        let set_position = self
            .lua
            .create_function(move |_, (x, y, z): (f32, f32, f32)| {
                let mut world = shared.borrow_mut();
                let position = Vec3::new(x, y, z);
                world.position = position;
                world.pending_position = Some(position);
                Ok(())
            })
            .map_err(lua_error)?;
        pebble
            .set("set_position", set_position)
            .map_err(lua_error)?;

        let shared = world.clone();
        let set_block = self
            .lua
            .create_function(move |_, (x, y, z, block): (i32, i32, i32, Value)| {
                let state = block_state(block).map_err(mlua::Error::RuntimeError)?;
                let mut world = shared.borrow_mut();
                if !world.online {
                    return Err(mlua::Error::RuntimeError(
                        "pebble.set_block needs an online connection (run with --online)"
                            .to_owned(),
                    ));
                }
                if !world.editable {
                    return Err(mlua::Error::RuntimeError(
                        "pebble.set_block: the current realm is not editable".to_owned(),
                    ));
                }
                world.edits.push(([x, y, z], state));
                Ok(())
            })
            .map_err(lua_error)?;
        pebble.set("set_block", set_block).map_err(lua_error)?;

        let send_packet = self
            .lua
            .create_function(move |_, text: String| {
                let packet: Json = serde_json::from_str(&text).map_err(|err| {
                    mlua::Error::RuntimeError(format!("pebble.send_packet: invalid JSON: {err}"))
                })?;
                if !packet.is_object() || packet.get("type").and_then(Json::as_str).is_none() {
                    return Err(mlua::Error::RuntimeError(
                        "pebble.send_packet: expected a JSON object with a string \"type\""
                            .to_owned(),
                    ));
                }
                let mut world = world.borrow_mut();
                if !world.online {
                    return Err(mlua::Error::RuntimeError(
                        "pebble.send_packet needs an online connection (run with --online)"
                            .to_owned(),
                    ));
                }
                world.packets.push(packet);
                Ok(())
            })
            .map_err(lua_error)?;
        pebble.set("send_packet", send_packet).map_err(lua_error)?;

        Ok(())
    }

    fn command_names(&self) -> Vec<String> {
        let Ok(pebble) = self.lua.globals().get::<Table>("pebble") else {
            return Vec::new();
        };
        let Ok(commands) = pebble.get::<Table>("_commands") else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for pair in commands.pairs::<Value, Value>() {
            let Ok((key, value)) = pair else { continue };
            if let (Value::String(name), Value::Function(_)) = (key, value) {
                names.push(name.to_string_lossy().to_ascii_lowercase());
            }
        }
        names
    }

    fn call_command(&self, name: &str, args: &str) -> mlua::Result<()> {
        let pebble: Table = self.lua.globals().get("pebble")?;
        let commands: Table = pebble.get("_commands")?;
        let handler: Function = commands.get(name)?;
        handler.call::<()>(args)
    }

    fn call_update(&self, dt: f32) -> mlua::Result<()> {
        let update: Value = self.lua.globals().get("update")?;
        if let Value::Function(function) = update {
            function.call::<()>(dt)?;
        }
        Ok(())
    }

    /// Take all lines queued by `pebble.chat`.
    fn drain_outbox(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let Ok(pebble) = self.lua.globals().get::<Table>("pebble") else {
            return lines;
        };
        let Ok(outbox) = pebble.get::<Table>("_outbox") else {
            return lines;
        };
        let len = outbox.raw_len();
        for index in 1..=len {
            if let Ok(Value::String(text)) = outbox.raw_get::<Value>(index) {
                lines.push(text.to_string_lossy());
            }
            let _ = outbox.raw_set(index, Value::Nil);
        }
        lines
    }

    fn take_popups(&self) -> Vec<Result<(Option<RegistryKey>, PopupSpec), String>> {
        let mut out = Vec::new();
        let Ok(pebble) = self.lua.globals().get::<Table>("pebble") else {
            return out;
        };
        let Ok(requests) = pebble.get::<Table>("_popup_requests") else {
            return out;
        };
        let len = requests.raw_len();
        for index in 1..=len {
            let Ok(Value::Table(request)) = requests.raw_get::<Value>(index) else {
                continue;
            };
            let _ = requests.raw_set(index, Value::Nil);
            let Ok(spec_table) = request.get::<Table>("spec") else {
                out.push(Err("pebble.popup: spec must be a table".to_owned()));
                continue;
            };
            let parsed = parse_popup_spec(&spec_table, 0);
            let callback = request.get::<Value>("callback").unwrap_or(Value::Nil);
            let key = match callback {
                Value::Function(function) => match self.lua.create_registry_value(function) {
                    Ok(key) => Some(key),
                    Err(err) => {
                        out.push(Err(lua_error(err)));
                        continue;
                    }
                },
                Value::Nil => None,
                _ => {
                    out.push(Err(
                        "pebble.popup: callback must be a function or nil".to_owned()
                    ));
                    continue;
                }
            };
            match parsed {
                Ok(spec) => out.push(Ok((key, spec))),
                Err(err) => out.push(Err(err)),
            }
        }
        out
    }

    fn call_popup_callback(&self, key: &RegistryKey, result: &PopupResult) -> mlua::Result<()> {
        let function: Function = self.lua.registry_value(key)?;
        let table = self.lua.create_table()?;
        table.set("button", result.button.clone())?;
        let values = self.lua.create_table()?;
        for (id, value) in &result.values {
            match value {
                PopupValue::Text(text) => values.set(id.as_str(), text.clone())?,
                PopupValue::Bool(flag) => values.set(id.as_str(), *flag)?,
            }
        }
        table.set("values", values)?;
        function.call::<()>(table)
    }
}

/// Loaded Lua mods and their registered `;commands`.
pub(crate) struct LuaMods {
    mods: Vec<LuaMod>,
    /// Lower-case command name -> owning mod index.
    commands: HashMap<String, usize>,
    /// Chat lines waiting to be pushed into `Chat`.
    pending: Vec<String>,
    popup_callbacks: HashMap<u64, (usize, Option<RegistryKey>)>,
    pending_popups: Vec<PopupSpec>,
    next_popup_id: u64,
    /// Player/world state shared with every mod's `pebble` API.
    world: Rc<RefCell<LuaWorld>>,
}

impl LuaMods {
    /// Load `mods/*.lua` (or `$PEBBLE_MODS`). Missing directory = no mods.
    pub(crate) fn load() -> Self {
        let dir = std::env::var("PEBBLE_MODS").unwrap_or_else(|_| "mods".to_owned());
        Self::load_dir(Path::new(&dir))
    }

    pub(crate) fn load_dir(dir: &Path) -> Self {
        let world = Rc::new(RefCell::new(LuaWorld::default()));
        let mut mods = Self {
            mods: Vec::new(),
            commands: HashMap::new(),
            pending: Vec::new(),
            popup_callbacks: HashMap::new(),
            pending_popups: Vec::new(),
            next_popup_id: 0,
            world: world.clone(),
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return mods;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "lua"))
            .collect();
        files.sort();

        for path in files {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            match LuaMod::new(name.clone(), &path, world.clone()) {
                Ok(module) => {
                    let lines = module.drain_outbox();
                    mods.mods.push(module);
                    mods.pending.extend(lines);
                    mods.scan_commands();
                    let errors = mods.collect_popups();
                    mods.pending.extend(errors);
                    println!("pebble_client: loaded lua mod {}", path.display());
                }
                Err(err) => {
                    mods.pending
                        .push(format!("lua mod {} failed to load: {err}", path.display()));
                }
            }
        }
        mods
    }

    /// Shared world state for the Lua API (see [`LuaWorld`]).
    pub(crate) fn world_mut(&mut self) -> std::cell::RefMut<'_, LuaWorld> {
        self.world.borrow_mut()
    }

    fn scan_commands(&mut self) {
        for index in 0..self.mods.len() {
            let names = self.mods[index].command_names();
            for name in names {
                // First registered mod wins; builtins run before mods.
                self.commands.entry(name).or_insert(index);
            }
        }
    }

    fn collect_popups(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        for index in 0..self.mods.len() {
            let requests = self.mods[index].take_popups();
            let mod_name = self.mods[index].name.clone();
            for request in requests {
                match request {
                    Ok((callback, mut spec)) => {
                        self.next_popup_id += 1;
                        spec.id = self.next_popup_id;
                        self.popup_callbacks.insert(spec.id, (index, callback));
                        self.pending_popups.push(spec);
                    }
                    Err(err) => errors.push(format!("lua {mod_name}: {err}")),
                }
            }
        }
        errors
    }

    /// Popups requested since the last call (already parsed).
    pub(crate) fn take_popups(&mut self) -> Vec<PopupSpec> {
        std::mem::take(&mut self.pending_popups)
    }

    /// Resolve a popup: call its Lua callback with the result and return chat
    /// lines produced by the callback.
    pub(crate) fn complete_popup(&mut self, result: PopupResult) -> Vec<String> {
        let Some((index, key)) = self.popup_callbacks.remove(&result.popup_id) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if let Some(key) = key {
            let call_result = self.mods[index].call_popup_callback(&key, &result);
            lines.extend(self.mods[index].drain_outbox());
            let _ = self.mods[index].lua.remove_registry_value(key);
            if let Err(err) = call_result {
                lines.push(format!("lua {}: {err}", self.mods[index].name));
            }
        }
        // The callback may register commands or open another popup.
        self.scan_commands();
        let popup_errors = self.collect_popups();
        lines.extend(popup_errors);
        lines
    }

    /// Registered mod command names, sorted (for `;help` / diagnostics).
    pub(crate) fn command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.commands.keys().cloned().collect();
        names.sort();
        names
    }

    /// Drain chat lines queued during load / update / commands.
    pub(crate) fn drain_chat(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }

    /// Call every mod's global `update(dt)`; returns chat lines to display.
    pub(crate) fn tick(&mut self, dt: f32) -> Vec<String> {
        for index in 0..self.mods.len() {
            let result = self.mods[index].call_update(dt);
            let lines = self.mods[index].drain_outbox();
            self.pending.extend(lines);
            match result {
                Ok(()) => self.mods[index].last_update_error = None,
                Err(err) => {
                    let message = format!("lua {}: {err}", self.mods[index].name);
                    if self.mods[index].last_update_error.as_deref() != Some(message.as_str()) {
                        self.mods[index].last_update_error = Some(message.clone());
                        self.pending.push(message);
                    }
                }
            }
        }
        // A mod may register commands or open popups lazily from `update`.
        self.scan_commands();
        let errors = self.collect_popups();
        self.pending.extend(errors);
        self.drain_chat()
    }

    /// If `input` is a `;cmd args` registered by a mod, run it and return its
    /// local chat lines (`Some` means handled).
    pub(crate) fn run_command(&mut self, input: &str) -> Option<Vec<String>> {
        let trimmed = input.trim();
        let rest = trimmed.strip_prefix(';')?;
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or_default().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        let args = parts.next().unwrap_or_default().trim();
        let index = *self.commands.get(&name)?;
        let result = self.mods[index].call_command(&name, args);
        let mut lines = self.mods[index].drain_outbox();
        if let Err(err) = result {
            lines.push(format!("lua {}: {err}", self.mods[index].name));
        }
        // Commands can register more commands or open popups while running.
        self.scan_commands();
        let popup_errors = self.collect_popups();
        lines.extend(popup_errors);
        Some(lines)
    }
}

/// Sync [`LuaWorld`] with the game resources and apply requests made from Lua.
///
/// Runs after chat/popup input (where mod commands execute), so a
/// `pebble.set_position` takes effect the same frame and queued
/// `pebble.set_block` / `pebble.send_packet` calls go out immediately.
pub(crate) fn lua_world_sync(
    mut mods: NonSendMut<LuaMods>,
    mut player: ResMut<Player>,
    net: Res<Net>,
    status: Res<NetStatus>,
) {
    let mut world = mods.world_mut();

    if let Some(position) = world.pending_position.take() {
        player.position = position;
        player.velocity = Vec3::ZERO;
    }
    world.position = player.position;
    world.online = net.0.is_some();
    world.editable = status.editable;

    match &net.0 {
        Some(handle) => {
            for (position, state) in world.edits.drain(..) {
                handle.send(NetCommand::Edit { position, state });
            }
            for packet in world.packets.drain(..) {
                handle.send(NetCommand::Raw(packet));
            }
        }
        None => {
            // Lua reports the offline error itself; never keep stale requests.
            world.edits.clear();
            world.packets.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_mods(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pebble_client_lua_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, source) in files {
            std::fs::write(dir.join(name), source).unwrap();
        }
        dir
    }

    #[test]
    fn loads_mods_registers_commands_and_queues_chat() {
        let dir = temp_mods(
            "basic",
            &[(
                "hello.lua",
                r#"
                pebble.command("hello", function(args)
                  pebble.chat("hi " .. args)
                end)
                pebble.chat("loaded")
                "#,
            )],
        );
        let mut mods = LuaMods::load_dir(&dir);
        assert_eq!(mods.drain_chat(), vec!["loaded".to_owned()]);
        assert_eq!(mods.command_names(), vec!["hello".to_owned()]);
        assert_eq!(
            mods.run_command(";hello there"),
            Some(vec!["hi there".to_owned()])
        );
        assert_eq!(mods.run_command(";missing"), None);
        // Plain /commands are not mod commands.
        assert_eq!(mods.run_command("/hello"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_runs_each_tick_and_lua_errors_are_reported() {
        let dir = temp_mods(
            "update",
            &[
                (
                    "tick.lua",
                    r#"
                    local n = 0
                    function update(dt)
                      n = n + 1
                      if n == 2 then pebble.chat("tick " .. n) end
                    end
                    pebble.command("count", function(_) pebble.chat("count " .. n) end)
                    "#,
                ),
                (
                    "broken.lua",
                    r#"
                    function update(_)
                      error("boom")
                    end
                    "#,
                ),
            ],
        );
        let mut mods = LuaMods::load_dir(&dir);
        mods.drain_chat();
        let first = mods.tick(0.016);
        assert!(first.iter().any(|line| line.contains("boom")));
        assert!(!first.iter().any(|line| line == "tick 2"));
        let second = mods.tick(0.016);
        assert!(second.iter().any(|line| line == "tick 2"));
        // Repeated identical update errors do not spam chat.
        assert!(!second.iter().any(|line| line.contains("boom")));
        let third = mods.tick(0.016);
        assert!(!third.iter().any(|line| line.contains("boom")));
        assert_eq!(mods.run_command(";count"), Some(vec!["count 3".to_owned()]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_api_parses_spec_and_calls_back() {
        let dir = temp_mods(
            "popup",
            &[(
                "p.lua",
                r#"
                pebble.command("ask", function(_)
                  pebble.popup({
                    title = "Hello",
                    description = "Pick things",
                    elements = {
                      { type = "text", id = "name", label = "Name", value = "Steve", placeholder = "name" },
                      { type = "toggle", id = "fly", label = "Fly", value = true },
                      { type = "yesno", id = "ok", label = "Sure?", value = false },
                    },
                    buttons = { "Yes", "No" },
                  }, function(result)
                    pebble.chat(result.button .. ":" .. result.values.name .. ":" .. tostring(result.values.fly) .. ":" .. tostring(result.values.ok))
                  end)
                end)
                "#,
            )],
        );
        let mut mods = LuaMods::load_dir(&dir);
        let _ = mods.drain_chat();
        assert_eq!(mods.run_command(";ask"), Some(Vec::new()));
        let popups = mods.take_popups();
        assert_eq!(popups.len(), 1);
        let spec = &popups[0];
        assert_eq!(spec.title, "Hello");
        assert_eq!(spec.elements.len(), 3);
        assert_eq!(spec.buttons.len(), 2);
        assert_eq!(spec.buttons[0].id, "yes");
        assert_eq!(spec.buttons[1].id, "no");
        let lines = mods.complete_popup(PopupResult {
            popup_id: spec.id,
            button: "yes".to_owned(),
            values: vec![
                ("name".to_owned(), PopupValue::Text("Alex".to_owned())),
                ("fly".to_owned(), PopupValue::Bool(false)),
                ("ok".to_owned(), PopupValue::Bool(true)),
            ],
        });
        assert_eq!(lines, vec!["yes:Alex:false:true".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn world_api_reads_position_and_queues_actions() {
        let dir = temp_mods(
            "world",
            &[(
                "w.lua",
                r#"
                pebble.command("where", function()
                  local p = pebble.get_position()
                  pebble.chat(string.format("%.1f %.1f %.1f", p.x, p.y, p.z))
                end)
                pebble.command("move", function()
                  pebble.set_position(10, 64, -3)
                end)
                pebble.command("block", function()
                  pebble.set_block(1, 2, 3, "stone")
                end)
                pebble.command("clear", function()
                  pebble.set_block(1, 2, 3, "air")
                end)
                pebble.command("packet", function()
                  pebble.send_packet('{"type":"ping","nonce":1}')
                end)
                "#,
            )],
        );
        let mut mods = LuaMods::load_dir(&dir);
        mods.world_mut().position = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(
            mods.run_command(";where"),
            Some(vec!["1.0 2.0 3.0".to_owned()])
        );

        // Offline: edits and raw packets are refused.
        let blocked = mods.run_command(";block").unwrap();
        assert!(blocked[0].contains("online"), "{blocked:?}");
        let blocked = mods.run_command(";packet").unwrap();
        assert!(blocked[0].contains("online"), "{blocked:?}");

        mods.world_mut().online = true;
        mods.world_mut().editable = true;
        mods.run_command(";move");
        assert_eq!(
            mods.world_mut().pending_position,
            Some(Vec3::new(10.0, 64.0, -3.0))
        );
        mods.run_command(";block");
        assert_eq!(
            mods.world_mut().edits,
            vec![([1, 2, 3], blocks::to_pebble_state(blocks::STONE))]
        );
        mods.world_mut().edits.clear();
        mods.run_command(";clear");
        assert_eq!(mods.world_mut().edits, vec![([1, 2, 3], 0)]);
        mods.run_command(";packet");
        assert_eq!(
            mods.world_mut().packets,
            vec![serde_json::json!({"type": "ping", "nonce": 1})]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn world_api_rejects_bad_block_arguments() {
        let dir = temp_mods(
            "world_bad",
            &[(
                "w.lua",
                r#"
                pebble.command("named", function()
                  pebble.set_block(0, 0, 0, "no_such_block")
                end)
                pebble.command("numbered", function()
                  pebble.set_block(0, 0, 0, 999)
                end)
                pebble.command("badjson", function()
                  pebble.send_packet("not json")
                end)
                "#,
            )],
        );
        let mut mods = LuaMods::load_dir(&dir);
        mods.world_mut().online = true;
        assert!(mods.run_command(";named").unwrap()[0].contains("unknown block"));
        assert!(mods.run_command(";numbered").unwrap()[0].contains("outside"));
        assert!(mods.run_command(";badjson").unwrap()[0].contains("invalid JSON"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_directory_loads_no_mods() {
        let mut mods = LuaMods::load_dir(Path::new("/nonexistent/pebble-mods-test"));
        assert!(mods.command_names().is_empty());
        assert!(mods.tick(0.016).is_empty());
        assert_eq!(mods.run_command(";anything"), None);
    }
}
