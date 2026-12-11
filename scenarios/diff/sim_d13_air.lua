-- scenarios/diff/sim_d13_air.lua: the Clean Air ordinance against air pollution.
--   The pollution simulator adds air pollution from industry, power plants and traffic into an air grid
--   every month; Clean Air is one of the ordinances that scale the industrial and plant emission
--   while it is on (and it costs a monthly fee, taken with the other ordinance money). The cases
--   run the same city with a coal plant and an industrial zone beside a residential zone:
--   off: no ordinance, the baseline of pollution, land value and growth.
--   on: Clean Air on from the start; compared with off by the diff, the recorded fields are
--       funds, month expense, land value, EQ/HQ and growth. The direction is not asserted.
--   late: Clean Air on after 3 months, off again after 6, so the build-up and the decay of the grid
--       are both seen.
-- Run: tools/sc4diff.py scenarios/diff/sim_d13_air.lua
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
  "sim_d13_air.off",
  "sim_d13_air.on",
  "sim_d13_air.late",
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
  step_zone(8, 7, 16, 10, 36, "zone.I")
  return true
end

main(function()
  case("sim_d13_air.off", function()
    if not city() then return end
    play({ "Ordinance - Clean Air" }, nil, nil, 8)
    leave_city()
  end)
  case("sim_d13_air.on", function()
    if not city() then return end
    play({ "Ordinance - Clean Air" }, 0, nil, 8)
    leave_city()
  end)
  case("sim_d13_air.late", function()
    if not city() then return end
    play({ "Ordinance - Clean Air" }, 3, 6, 9)
    leave_city()
  end)
end)
