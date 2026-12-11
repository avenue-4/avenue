-- scenarios/diff/sim_d13_nuclear.lua: the Nuclear Free Zone ordinance.
--   The ordinance forbids nuclear plants; the game answers whether it can be switched on and
--   what it costs per month. The cases record availability and on state, and the money:
--   plain: switched on in a city without a nuclear plant, 6 months, then off.
--   plant: a nuclear plant is placed first; the ordinance is then switched on, which shows
--       whether the placed plant keeps producing power (power_prod) and what it does to the funds.
-- Run: tools/sc4diff.py scenarios/diff/sim_d13_nuclear.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({ "sim_d13_nuclear.plain", "sim_d13_nuclear.plant" })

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


main(function()
  case("sim_d13_nuclear.plain", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 40, "road")
    step_zone(1, 12, 16, 15, 30, "zone.R")
    play({ "Ordinance - Nuclear Free Zone" }, 1, 5, 7)
    leave_city()
  end)
  case("sim_d13_nuclear.plant", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("Up4x5_NuclearPowerPlant", 9, 12, 0, "nuclear")
    step_net("Road", 11, 17, 11, 40, "road")
    step_zone(1, 12, 17, 15, 30, "zone.R")
    play({ "Ordinance - Nuclear Free Zone" }, 2, nil, 6)
    leave_city()
  end)
end)
