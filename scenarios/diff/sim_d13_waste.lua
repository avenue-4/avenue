-- scenarios/diff/sim_d13_waste.lua: the waste ordinances against garbage.
--   The pollution simulator keeps a garbage grid fed by every building and by landfill cells. The
--   waste ordinances change how much garbage is made or how much a landfill takes in:
--   Trash Presorting, Tire Recycling, Paper Reduction Act and Landfill Gas Recovery. Each costs
--   a monthly fee. The cases use a residential and industrial city with a landfill zone:
--   presort: Trash Presorting alone on from the start, compared with the baseline case.
--   tires: Tire Recycling alone on from the start.
--   paper: Paper Reduction alone on from the start.
--   gas: Landfill Gas Recovery alone on from the start (it needs the landfill to matter).
--   base: nothing on, the baseline all the others are compared with.
-- Run: tools/sc4diff.py scenarios/diff/sim_d13_waste.lua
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
  "sim_d13_waste.base",
  "sim_d13_waste.presort",
  "sim_d13_waste.tires",
  "sim_d13_waste.paper",
  "sim_d13_waste.gas",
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
  step_zone(8, 7, 16, 10, 24, "zone.I")
  step_zone(14, 7, 28, 10, 40, "zone.landfill")
  return true
end

local function run(name)
  if not city() then return end
  play({ name }, 0, nil, 8)
  leave_city()
end

main(function()
  case("sim_d13_waste.base", function()
    if not city() then return end
    play({}, nil, nil, 8)
    leave_city()
  end)
  case("sim_d13_waste.presort", function() run("Ordinance - Trash Presorting") end)
  case("sim_d13_waste.tires", function() run("Ordinance - Tire Recycling") end)
  case("sim_d13_waste.paper", function() run("Ordinance - Paper Reduction") end)
  case("sim_d13_waste.gas", function() run("Ordinance - Landfill Gas Recovery") end)
end)
