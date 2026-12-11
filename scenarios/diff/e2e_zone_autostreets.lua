-- scenarios/diff/e2e_zone_autostreets.lua: how many network cells a big R zone drag lays by itself (D01 of the e2e plan).
-- New tile (Timbuktu, small). Two 16x16 R drags far apart on flat ground, network counted over each box and over
-- the whole tile after each: the zone command's streets (cSC4ZoneManager::PlaceZone 0x1001993a8 street flag, called
-- from the command 0x10070711d) and a plain neighbour drag whose streets can only come from the same flag.
-- The "street option" off variant is not reachable from Lua (the flag is the zone tool's f68 of
-- cSC4ViewInputControlZone::PlaceZone 0x1003c5972, set by the UI option), so it is TODO(e2e-ui): the Rust test T01/T02
-- covers it through the UI. Arguments: the prelude's, region:<name>, stay. Run: tools/sc4diff.py scenarios/diff/e2e_zone_autostreets.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "diff.e2e_zone_autostreets" })

local BOXES = {
  { "A", 8, 8, 23, 23 },
  { "B", 40, 8, 55, 23 },
}

main(function()
  case("diff.e2e_zone_autostreets", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    value("base.network.all", count("Network"))
    for _, b in ipairs(BOXES) do
      local name, x1, z1, x2, z2 = b[1], b[2], b[3], b[4], b[5]
      value(name .. ".before.network", count("Network", x1 - 1, z1 - 1, x2 + 1, z2 + 1))
      step_zone(1, x1, z1, x2, z2, "zone." .. name)
      -- Streets the zone tool laid: network cells in and one cell around the box.
      value(name .. ".after.network", count("Network", x1 - 1, z1 - 1, x2 + 1, z2 + 1))
      value(name .. ".after.network.all", count("Network"))
      -- Street cells along the box's four edges and in its inner rows, to see the pattern, not only the sum.
      value(name .. ".network.top", count("Network", x1, z1, x2, z1))
      value(name .. ".network.bottom", count("Network", x1, z2, x2, z2))
      value(name .. ".network.left", count("Network", x1, z1, x1, z2))
      value(name .. ".network.right", count("Network", x2, z1, x2, z2))
      value(name .. ".network.inner", count("Network", x1 + 1, z1 + 1, x2 - 1, z2 - 1))
    end
    if not argval("stay") then leave_city() end
  end)
end)
