-- scenarios/diff/terraform_god_mode.lua: the landscape brushes of a founded city (raise, lower, level, trees) as a
--   player drags them, with the terrain altitude, the funds and the 19-grid snapshot compared.
--   raise_and_lower_terrain: raise one box and lower another, altitude and funds before/after;
--   level_terrain_for_build: a sloped box levelled, then a road and a zone built on it;
--   mayor_mode_trees_desirability: maple trees planted around a residential zone, 4 months of land value;
--   slope_road_cost_contrast: the same road on flat ground and over a raised ridge, cost and altitude.
--   Needs the UI input (sc4test.click_item, altitude); a binary without it skips the case.
-- Run: tools/sc4diff.py scenarios/diff/terraform_god_mode.lua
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
use("terrain")

local function can_terraform()
  if not port_has("click_item") or not port_has("altitude") then
    skip("no UI input (sc4test.click_item/altitude)")
    return false
  end
  return true
end

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  return true
end

-- The altitude of the middle cell of a box, as a number or nil.
local function alt(x, z)
  local a = port("altitude", x, z)
  value("alt." .. x .. "." .. z, tostring(a))
  return type(a) == "number" and a or nil
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".landvalue", tostring(s.landvalue))
  end
  return s
end

-- A brush over a box; the altitude of its centre and the funds taken are values; `dir` is +1 raise, -1 lower, 0 level.
local function brush(menu, x1, z1, x2, z2, dir)
  local cx, cz = math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2)
  local a0, f0 = alt(cx, cz), play_funds()
  TERR.mayor_brush(menu, x1, z1, x2, z2, 12)
  local a1, f1 = alt(cx, cz), play_funds()
  if f0 ~= nil and f1 ~= nil then value(menu .. ".cost", f0 - f1) end
  if a0 and a1 then
    if dir > 0 then expect(a1 >= a0, menu .. " lowered the terrain " .. a0 .. " -> " .. a1) end
    if dir < 0 then expect(a1 <= a0, menu .. " raised the terrain " .. a0 .. " -> " .. a1) end
  end
  return a0, a1
end

local function road_cost(x1, z1, x2, z2, tag)
  local before = play_funds()
  local st = call("PlaceNetwork", 0, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
  value(tag .. ".altitude", tostring(port("altitude", x1, z1)) .. " " .. tostring(port("altitude", x2, z2)))
  return st
end

main(function()
  case("terraform_god_mode.raise_and_lower_terrain", function()
    if not can_terraform() or not fresh() then return end
    port("deposit", 2000000)
    look("m0")
    brush("raise", 20, 20, 26, 26, 1)
    look("raised")
    brush("lower", 40, 20, 46, 26, -1)
    look("lowered")
    brush("raise", 20, 20, 26, 26, 1)
    look("raised2")
    if advance_month() then look("m1") else fail_at(1, "the date did not move") end
    leave_city()
  end)

  case("terraform_god_mode.level_terrain_for_build", function()
    if not can_terraform() or not fresh() then return end
    port("deposit", 2000000)
    brush("raise", 20, 30, 24, 34, 1)
    brush("raise", 20, 30, 24, 34, 1)
    look("hill")
    brush("level", 18, 28, 26, 36, 0)
    look("levelled")
    road_cost(19, 29, 27, 29, "road")
    step_zone(1, 19, 30, 27, 34, "zone.R")
    look("built")
    if advance_month() then look("m1") else fail_at(1, "the date did not move") end
    leave_city()
  end)

  case("terraform_god_mode.mayor_mode_trees_desirability", function()
    if not can_terraform() or not fresh() then return end
    step_lot("coal", 7, 2, 0, "plant")
    step_net("Road", 11, 6, 11, 40, "road")
    step_zone(1, 12, 6, 15, 17, "zone.R")
    step_zone(4, 12, 24, 15, 31, "zone.Cs")
    step_zone(8, 7, 6, 10, 28, "zone.ID")
    step_net("Pipe", 16, 6, 16, 12, "pipe")
    step_lot("tower", 17, 6, 0, "tower")
    look("m0")
    local n0 = count("Flora", 16, 4, 22, 20)
    if TERR.pick("maple") then TERR.drag(17, 4, 22, 20, 16) end
    TERR.drop()
    value("flora", tostring(n0) .. " -> " .. tostring(count("Flora", 16, 4, 22, 20)))
    look("planted")
    local k = 1
    while k <= 4 do
      if not advance_month() then fail_at(1, "the date did not move in month " .. k) break end
      look("m" .. k)
      k = k + 1
    end
    leave_city()
  end)

  case("terraform_god_mode.slope_road_cost_contrast", function()
    if not can_terraform() or not fresh() then return end
    port("deposit", 2000000)
    look("flat")
    local st0 = road_cost(8, 40, 30, 40, "flat")
    expect(st0 == 0, "the flat road was refused: " .. tostring(st0))
    local k = 1
    while k <= 3 do
      brush("raise", 14, 50, 20, 58, 1)
      k = k + 1
    end
    look("ridge")
    road_cost(8, 54, 30, 54, "ridge")
    look("m0")
    if advance_month() then look("m1") else fail_at(1, "the date did not move") end
    leave_city()
  end)
end)
