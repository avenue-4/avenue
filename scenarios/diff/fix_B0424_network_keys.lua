-- scenarios/diff/fix_B0424_network_keys.lua: the keyboard shortcuts of the monorail, dirt road,
-- one-way road and ground highway tools (community fix B0424, setting b0424_network_tool_keys).
-- The city view's command handler knows the four network tools, but the shipped city key config
-- binds no key to them (only plain E and Y, the zoning tools), so in the original Control Y,
-- Control E, Shift E and Alt E do not open them. The community fix registers those four keys when
-- they are free. With fixes off the port must answer each key like the original; with the fix on,
-- each key makes its network tool current.
--   keys: in an empty new town, plain E first (a bound key: the tool must change, proving that keys
--     reach the game), then each of the four keys, with Escape between them (the clean first case).
-- Recorded: the current input control's class (sc4test.tool) before and after each key.
-- Checked: the case against the original's recording (original_gate; the recordings are the fixes-off behaviour), and in
-- every setting: no tool is current before a key, each key is accepted, plain E makes the zone tool current (the keys
-- reach the game) and Escape leaves no tool current after every key.
-- Run: tools/sc4diff.py scenarios/diff/fix_B0424_network_keys.lua
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "fix_B0424.keys" })

local KEYS = { "e", "ctrl+y", "ctrl+e", "shift+e", "alt+e" }

local function tool_text()
  return tostring(port("tool"))
end

local ZONE_TOOL = "cSC4ViewInputControlZone"

main(function()
  local region = argval("region", "Timbuktu")

  case("fix_B0424.keys", function()
    if not play_new_city(region, "small") then return end
    port("mouse", 512, 384)
    frames(10)
    local i = 1
    while KEYS[i] do
      local k = KEYS[i]
      local tag = string.gsub(k, "[^%w]", "_")
      local before = tool_text()
      value(tag .. ".before", before)
      local ok, why = port("key", k)
      value(tag .. ".sent", tostring(ok) .. " " .. tostring(why))
      frames(10)
      local after = tool_text()
      value(tag .. ".after", after)
      port("key", "escape")
      frames(10)
      local escaped = tool_text()
      value(tag .. ".escaped", escaped)
      if sc4test then
        expect_eq(before, "nil", k .. ": a tool is current before the key")
        expect_eq(ok, true, k .. ": the key was not accepted: " .. tostring(why))
        if k == "e" then expect_eq(after, ZONE_TOOL, "plain E did not make the zone tool current") end
        expect_eq(escaped, "nil", k .. ": a tool is still current after Escape")
      end
      i = i + 1
    end
  end)
end)
