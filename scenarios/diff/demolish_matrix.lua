-- scenarios/diff/demolish_matrix.lua: the demolish tool over everything a city holds.
--   demolish_developed_lots: a town grown 4 months, then its R, C and I lots bulldozed; funds, occupants and the
--     two following monthly censuses;
--   demolish_networks_and_utilities: a road, rail, pipe and power line each demolished, cost and grids compared;
--   demolish_civic_and_power: school, clinic and coal plant bulldozed, the monthly expense before and after;
--   demolish_rubble_and_regrow: developed lots bulldozed without dezoning, 4 months of regrowth.
-- Run: tools/sc4diff.py scenarios/diff/demolish_matrix.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "demolish_matrix.demolish_civic_and_power", "demolish_matrix.demolish_developed_lots", "demolish_matrix.demolish_networks_and_utilities", "demolish_matrix.demolish_rubble_and_regrow" })

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 17, "zone.R")
  step_zone(4, 12, 24, 15, 31, "zone.Cs")
  step_zone(8, 7, 6, 10, 28, "zone.ID")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".buildings", count("Building", 0, 0, 63, 63))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- A demolish of a box: status, cost and the buildings and network occupants left (values), status expected 0.
local function bulldoze(x1, z1, x2, z2, tag, mode)
  local f0 = play_funds()
  local b0 = count("Building", x1, z1, x2, z2)
  local n0 = count("Network", x1, z1, x2, z2)
  local st, cost = call("Demolish", x1, z1, x2, z2, mode or "None")
  frames(3)
  local f1 = play_funds()
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds", f0 - f1) end
  value(tag .. ".buildings", tostring(b0) .. " -> " .. tostring(count("Building", x1, z1, x2, z2)))
  value(tag .. ".network", tostring(n0) .. " -> " .. tostring(count("Network", x1, z1, x2, z2)))
  expect_eq(st, 0, "Demolish " .. tag)
  return b0, n0
end

main(function()
  case("demolish_matrix.demolish_developed_lots", function()
    if not town() then return end
    look("m0")
    if not months(1, 4) then return end
    local b0 = count("Building", 7, 6, 15, 31)
    bulldoze(12, 6, 15, 17, "R", "None")
    bulldoze(12, 24, 15, 31, "C", "None")
    bulldoze(7, 6, 10, 28, "I", "None")
    look("bulldozed")
    value("buildings.lost", tostring(b0) .. " -> " .. tostring(count("Building", 7, 6, 15, 31)))
    expect(count("Building", 7, 6, 15, 31) <= b0, "the bulldozed box has more buildings than before")
    months(5, 6)
    leave_city()
  end)

  case("demolish_matrix.demolish_networks_and_utilities", function()
    if not town() then return end
    step_net("Rail", 20, 6, 20, 20, "rail")
    step_net("PowerLine", 8, 8, 8, 14, "powerline")
    step_net("Pipe", 16, 20, 16, 26, "pipe2")
    look("m0")
    bulldoze(11, 30, 11, 36, "road", "None")
    look("road")
    bulldoze(20, 6, 20, 20, "rail", "None")
    look("rail")
    bulldoze(16, 20, 16, 26, "pipe", "None")
    look("pipe")
    bulldoze(8, 8, 8, 14, "powerline", "None")
    look("powerline")
    months(1, 2)
    leave_city()
  end)

  case("demolish_matrix.demolish_civic_and_power", function()
    if not town() then return end
    step_lot("school", 20, 10, 0, "school")
    step_lot("clinic", 20, 16, 0, "clinic")
    months(1, 2)
    local s0 = look("before")
    bulldoze(20, 10, 22, 12, "school", "None")
    bulldoze(20, 16, 21, 18, "clinic", "None")
    bulldoze(7, 2, 10, 5, "plant", "None")
    months(3, 4)
    local s1 = look("after")
    if s0 and s1 then
      value("expense", tostring(snapnum(s0, "month_expense")) .. " -> " .. tostring(snapnum(s1, "month_expense")))
      expect(snapnum(s1, "month_expense") <= snapnum(s0, "month_expense"), "the expenses rose after demolishing the civic lots")
    end
    leave_city()
  end)

  case("demolish_matrix.demolish_rubble_and_regrow", function()
    if not town() then return end
    if not months(1, 4) then return end
    bulldoze(12, 6, 15, 17, "R", "None")
    bulldoze(7, 6, 10, 17, "I", "None")
    look("rubble")
    months(5, 8)
    value("regrown", count("Building", 7, 6, 15, 17))
    leave_city()
  end)
end)
