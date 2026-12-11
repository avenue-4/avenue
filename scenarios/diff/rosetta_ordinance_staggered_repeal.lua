-- scenarios/diff/rosetta_ordinance_staggered_repeal.lua: ordinances in a populated town with every civic service,
--   where the monthly money of an ordinance depends on the city (population, department figures), unlike the
--   empty-city cost cases.
--   bundle_staggered_repeal: six safety, health and education ordinances enacted together at month 2, then one
--     repealed per month (months 3..8) in a fixed order, so each month's expense drop is one ordinance's share;
--   availability_census: no toggles; the availability and state of all twenty ordinances at months 0, 2, 4 and 6
--     while the town grows (availability rules read the population and the simulators);
--   same_frame_flip_flop: three ordinances switched on, off and on again in the same paused frame, the funds after
--     each switch (enactment and repeal money land in the pending amount), then two months;
--   environment_pack: Clean Air, Car Smogging, Carpool Incentive, Tire Recycling and Trash Presorting enacted at
--     month 3 over the town's medium-density industry; pollution grids, land value and demand for four more months.
--   Each month: the snapshot (crime, EQ, HQ, money, grids), the funds and the state of the case's ordinances.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_ordinance_staggered_repeal.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local BUNDLE = { "Ordinance - Neighborhood Watch", "Ordinance - Youth Curfew", "Ordinance - Smoke Detectors",
  "Ordinance - Free Clinics", "Ordinance - Pro-reading campaign", "Ordinance - Junior Sports" }
local FLIP = { "Ordinance - Clean Air", "Ordinance - Car Smogging", "Ordinance - Trash Presorting" }
local GREEN = { "Ordinance - Clean Air", "Ordinance - Car Smogging", "Ordinance - Carpool Incentive",
  "Ordinance - Tire Recycling", "Ordinance - Trash Presorting" }

-- Hex id of an ordinance by its catalog name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Short lower-case key of an ordinance name ("Ordinance - Clean Air" -> "clean_air").
local function short(name)
  local s = string.gsub(name, "^Ordinance %- ", "")
  s = string.gsub(string.lower(s), "[^a-z]+", "_")
  return s
end

-- Availability and on state of each named ordinance as values.
local function states(tag, names)
  local i = 1
  while names[i] do
    local id = oid(names[i])
    if id then
      local av, on = port("ordinance", id)
      value(tag .. ".ord." .. short(names[i]), tostring(av) .. " " .. tostring(on))
    else
      value(tag .. ".ord." .. short(names[i]), "not in catalog")
    end
    i = i + 1
  end
end

local function look(tag, names)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  if names then states(tag, names) end
  return s
end

local function run_months(first, last, names, hook)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k, names)
    if hook then hook(k) end
    k = k + 1
  end
  return true
end

-- One ordinance switched; the status and the funds right after.
local function switch(name, on, tag)
  local id = oid(name)
  if not expect(id ~= nil, "no catalog ordinance " .. name) then return end
  local f0 = play_funds()
  local ok = port("set_ordinance", id, on)
  local f1 = play_funds()
  local av, now = port("ordinance", id)
  value(tag, tostring(ok) .. " avail " .. tostring(av) .. " on " .. tostring(now))
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f1 - f0) end
end

-- The town of the balanced cases: coal plant 7..10 x 2..5, roads x = 11 and x = 21, residential 12..15,
-- light industry 7..10, a pipe at x = 16 with a tower, and a precinct, fire station, clinic and school beside
-- the east road. The industry zone is medium density (zone 8), which grows the polluting kinds.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  local rows = { { "police", 9 }, { "fire", 13 }, { "clinic", 17 }, { "school", 21 } }
  local i = 1
  while rows[i] do
    local lot = lot_named(PLAY.LOTS[rows[i][1]])
    step_lot(rows[i][1], 21 - lot.w, rows[i][2], 0, rows[i][1])
    i = i + 1
  end
  return true
end

main(function()
  case("rosetta_ordinance_staggered_repeal.bundle_staggered_repeal", function()
    if not town() then return end
    look("m0", BUNDLE)
    if not run_months(1, 2, BUNDLE) then return end
    local i = 1
    while BUNDLE[i] do
      switch(BUNDLE[i], true, "enact." .. short(BUNDLE[i]))
      i = i + 1
    end
    look("enacted", BUNDLE)
    run_months(3, 8, BUNDLE, function(k)
      local name = BUNDLE[k - 2]
      if name then switch(name, false, "repeal.m" .. k .. "." .. short(name)) end
    end)
    leave_city()
  end)

  case("rosetta_ordinance_staggered_repeal.availability_census", function()
    if not town() then return end
    local all, i = {}, 1
    while SC4ORDINANCES[i] do
      table.insert(all, SC4ORDINANCES[i][1])
      i = i + 1
    end
    look("m0", all)
    local k = 1
    while k <= 6 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        break
      end
      if math.mod(k, 2) == 0 then look("m" .. k, all) end
      k = k + 1
    end
    leave_city()
  end)

  case("rosetta_ordinance_staggered_repeal.same_frame_flip_flop", function()
    if not town() then return end
    look("m0", FLIP)
    local i = 1
    while FLIP[i] do
      local key = short(FLIP[i])
      switch(FLIP[i], true, "on1." .. key)
      switch(FLIP[i], false, "off." .. key)
      switch(FLIP[i], true, "on2." .. key)
      i = i + 1
    end
    look("flipped", FLIP)
    run_months(1, 2, FLIP)
    leave_city()
  end)

  case("rosetta_ordinance_staggered_repeal.environment_pack", function()
    if not town() then return end
    look("m0", GREEN)
    if not run_months(1, 3, GREEN) then return end
    local i = 1
    while GREEN[i] do
      switch(GREEN[i], true, "enact." .. short(GREEN[i]))
      i = i + 1
    end
    look("enacted", GREEN)
    run_months(4, 7, GREEN)
    leave_city()
  end)
end)
