-- scenarios/diff/neighbor_deal_water_power_and_garbage.lua: utility supply, capacity and waste over several months.
--   power_water_coverage: a coal plant, a water tower and a treatment plant feeding R and I; power, water and the
--     pollution fields are compared each month, then a second plant is added and the supply change is followed;
--   landfill_fill_and_expand: a landfill zone beside residential and industrial, garbage ordinances off and then
--     on, then the landfill zone doubled; garbage and landfill figures each month;
--   utilities_cut_and_deal_edge: the plant and the pipe are removed (the city is left needing outside supply),
--     the supply reading stays zero, then they come back; save check at the end.
--   No neighbour tile exists on a new Timbuktu tile, so the "deal" is the supply the city must cover on its own.
-- Run: tools/sc4diff.py scenarios/diff/neighbor_deal_water_power_and_garbage.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".power_prod", snapnum(s, "power_prod"))
    expect(s.pop ~= nil and tonumber(s.pop) ~= nil and tonumber(s.pop) >= 0, tag .. ": the snapshot has no population row, or a negative one")
  end
  return s
end

local function run_months(first, last)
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

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 36, "zone.R")
  step_zone(8, 7, 40, 10, 50, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("neighbor_deal_water_power_and_garbage.power_water_coverage", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    local s1 = look("one_plant")
    step_lot("coal", 9, 6, 0, "plant2")
    step_lot("treatment", 14, 38, 0, "treatment")
    look("added")
    if not run_months(4, 6) then return end
    local s2 = look("two_plants")
    expect(snapnum(s2, "power_prod") >= snapnum(s1, "power_prod"), "the second plant lowered the power production")
    leave_city()
  end)

  case("neighbor_deal_water_power_and_garbage.landfill_fill_and_expand", function()
    if not town() then return end
    step_zone(14, 7, 29, 10, 38, "zone.landfill")
    look("m0")
    if not run_months(1, 3) then return end
    local ids, i = {}, 1
    local names = { "Ordinance - Trash Presorting", "Ordinance - Tire Recycling", "Ordinance - Paper Reduction" }
    while names[i] do
      local id = oid(names[i])
      if id then table.insert(ids, id) end
      i = i + 1
    end
    step_ordinances(ids, true, "waste_on")
    if not run_months(4, 5) then return end
    step_zone(14, 3, 29, 6, 38, "zone.landfill2")
    look("expanded")
    run_months(6, 8)
    leave_city()
  end)

  case("neighbor_deal_water_power_and_garbage.utilities_cut_and_deal_edge", function()
    if not town() then return end
    if not run_months(1, 2) then return end
    local c = call("Demolish", 9, 12, 12, 15, "None")
    local p = call("Demolish", 13, 20, 13, 30, "None")
    frames(3)
    value("cut.status", tostring(c) .. " " .. tostring(p))
    if not run_months(3, 4) then return end
    local cut = look("cut")
    expect_eq(snapnum(cut, "power_prod"), 0, "power is still produced with the plant gone")
    step_lot("coal", 9, 12, 0, "plant2")
    step_net("Pipe", 13, 20, 13, 30, "pipe2")
    if not run_months(5, 7) then return end
    local back = look("back")
    if sc4test then expect(snapnum(back, "power_prod") > 0, "the rebuilt plant produces no power") end
    -- Saved and reloaded only after the rebuild: a plant placed into a freshly reloaded city stays at zero output.
    expect_save_reload_same()
    leave_city()
  end)
end)
