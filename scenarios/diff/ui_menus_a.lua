-- scenarios/diff/ui_menus_a.lua: the build menus of the mayor tab, one case per menu (or pair),
-- on a new established small town: the secondary/tertiary route is clicked the way a player does
-- (scenarios/lua/ui_routes.lua UIR.MENU, ui_route_open), then the catalog rows on screen are
-- read (sc4test.catalog -> ui_catalog) and recorded: the item count, the enabled count and the
-- sorted item ids with their enabled flag. The original and the port must list the same items.
--   roads, highways, rail, transit, air, sea, power, water, garbage, police_fire (two menus),
--   health_education (two menus), parks.
-- Run: tools/sc4diff.py scenarios/diff/ui_menus_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("ui")
use("ui_routes")

-- One menu: open its route, record the catalog.
local function look_menu(menu)
  local ok, why = ui_route_open(UIR.MENU[menu])
  if not expect(ok, menu .. ": route did not open: " .. tostring(why)) then
    value(menu .. ".open", tostring(why))
    return
  end
  frames(5)
  local cat = ui_catalog()
  local ids = {}
  local enabled = 0
  for id, c in pairs(cat) do
    table.insert(ids, id)
    if c.enabled then enabled = enabled + 1 end
  end
  table.sort(ids)
  value(menu .. ".items", table.getn(ids))
  value(menu .. ".enabled", enabled)
  local parts = {}
  local i = 1
  while ids[i] do
    local flag = "0"
    if cat[ids[i]].enabled then flag = "1" end
    table.insert(parts, ids[i] .. ":" .. flag)
    i = i + 1
  end
  value(menu .. ".ids", table.concat(parts, " "))
  ui_do("key:esc")
  frames(3)
end

local function menu_case(name, menus)
  case("ui_menus_a." .. name, function()
    if not port_has("catalog") then
      return skip("no sc4test.catalog in this binary")
    end
    dump_only("catalog rows compared with the original offline")
    if not play_new_city("Timbuktu", "small") then return end
    value("funds", play_funds())
    local i = 1
    while menus[i] do
      look_menu(menus[i])
      i = i + 1
    end
    leave_city()
  end)
end

main(function()
  menu_case("roads", { "roads" })
  menu_case("highways", { "highways" })
  menu_case("rail", { "rail" })
  menu_case("transit", { "transit" })
  menu_case("air", { "air" })
  menu_case("sea", { "sea" })
  menu_case("power", { "power" })
  menu_case("water", { "water" })
  menu_case("garbage", { "garbage" })
  menu_case("police_fire", { "police", "fire" })
  menu_case("health_education", { "health", "education" })
  menu_case("parks", { "parks" })
end)
