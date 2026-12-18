-- Example Pebble client Lua mod (loaded from mods/*.lua at startup).
-- Local commands start with ';'; pebble.chat writes only to your own chat log.

local uptime = 0

pebble.command("hello", function(args)
  local who = args ~= "" and args or "world"
  pebble.chat("hello " .. who .. " (from lua, client-side only)")
end)

pebble.command("uptime", function(_)
  pebble.chat(string.format("lua mod uptime: %.1fs", uptime))
end)

-- One popup can hold a text input, a toggle and a Yes/No selector.
pebble.command("ask", function(_)
  pebble.popup({
    title = "Example popup",
    description = "Elements are passed as an array; buttons are yes/no here.",
    elements = {
      { type = "text", id = "name", label = "Your name", value = "", placeholder = "type a name" },
      { type = "toggle", id = "loud", label = "Loud mode", value = false },
      { type = "yesno", id = "confirm", label = "Confirm?", value = true },
    },
    buttons = { "Yes", "No" },
  }, function(result)
    pebble.chat("button=" .. result.button
      .. " name=" .. tostring(result.values.name)
      .. " loud=" .. tostring(result.values.loud)
      .. " confirm=" .. tostring(result.values.confirm))
  end)
end)

-- World API: local player position (same coordinates as ;pos / ;tp).
pebble.command("where", function(_)
  local p = pebble.get_position()
  pebble.chat(string.format("lua pos: %.2f, %.2f, %.2f", p.x, p.y, p.z))
end)

pebble.command("move", function(args)
  local x, y, z = args:match("^(%S+)%s+(%S+)%s+(%S+)$")
  if not x then
    pebble.chat("usage: ;move <x> <y> <z>")
    return
  end
  pebble.set_position(tonumber(x), tonumber(y), tonumber(z))
end)

-- ;block x y z <block id | name | air>  (sends edit_blocks; needs --online)
pebble.command("block", function(args)
  local x, y, z, block = args:match("^(%S+)%s+(%S+)%s+(%S+)%s+(.+)$")
  if not x then
    pebble.chat("usage: ;block <x> <y> <z> <name|id|air>")
    return
  end
  local ok, err = pcall(pebble.set_block, tonumber(x), tonumber(y), tonumber(z), block)
  pebble.chat(ok and ("block " .. block .. " at " .. x .. "," .. y .. "," .. z) or tostring(err))
end)

-- ;packet '{"type":"ping","nonce":1}'  (raw JSON packet; needs --online)
pebble.command("packet", function(args)
  local ok, err = pcall(pebble.send_packet, args)
  pebble.chat(ok and "packet queued" or tostring(err))
end)

-- Called every frame with the delta time in seconds.
function update(dt)
  uptime = uptime + dt
end
