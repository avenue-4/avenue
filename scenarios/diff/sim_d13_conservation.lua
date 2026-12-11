-- scenarios/diff/sim_d13_conservation.lua: Power Conservation and Water Conservation.
--   Power Conservation lowers the power every building asks for; Water Conservation lowers the
--   water every building uses. Both cost a monthly fee. The snapshot fields power_cons and
--   water_used show the effect directly, power_prod/water_cap show the supply side. The cases:
--   power: Power Conservation on after 2 months, compared with the use before and after.
--   water: Water Conservation on after 2 months, with a pump network feeding the zone.
--   both: both on from the start, then both off after 5 months, to see the use return.
-- Run: tools/sc4diff.py scenarios/diff/sim_d13_conservation.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d13_conservation.power",
  "sim_d13_conservation.water",
  "sim_d13_conservation.both",
})

-- Hex id of an ordinance from the catalog, by its name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Switches the named ordinances on or off and records what the game answers.
local function switch(names, on, tag)
  local ids = {}
  local i = 1
  while names[i] do
    local id = oid(names[i])
    if id then table.insert(ids, id) end
    i = i + 1
  end
  step_ordinances(ids, on, tag)
end

-- One month: advance, snapshot, funds and the month's money.
local function month(n)
  if not advance_month() then
    fail_at(1, "the date did not move in month " .. n)
    return false
  end
  local s = snapshot("m" .. n)
  value("funds.m" .. n, play_funds())
  if s then
    value("expense.m" .. n, s.month_expense)
    value("income.m" .. n, s.month_income)
  end
  return true
end

-- Plays `months` months; the ordinances `names` go on after `on_at` months and, when
-- `off_at` is set, off again after that many months.
local function play(names, on_at, off_at, months)
  snapshot("m0")
  if on_at == 0 then switch(names, true, "on") end
  local n = 1
  while n <= months do
    if not month(n) then return end
    if on_at ~= 0 and n == on_at then switch(names, true, "on") end
    if off_at and n == off_at then switch(names, false, "off") end
    n = n + 1
  end
end


local function city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 36, "zone.R")
  step_zone(4, 7, 16, 10, 30, "zone.C")
  step_net("Pipe", 16, 15, 16, 40, "pipe")
  step_lot("tower", 16, 15, 0, "tower")
  return true
end

main(function()
  case("sim_d13_conservation.power", function()
    if not city() then return end
    play({ "Ordinance - Power Conservation" }, 2, nil, 7)
    leave_city()
  end)
  case("sim_d13_conservation.water", function()
    if not city() then return end
    play({ "Ordinance - Water Conservation" }, 2, nil, 7)
    leave_city()
  end)
  case("sim_d13_conservation.both", function()
    if not city() then return end
    play({ "Ordinance - Power Conservation", "Ordinance - Water Conservation" }, 0, 5, 8)
    leave_city()
  end)
end)
