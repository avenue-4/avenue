-- scenarios/diff/rosetta_bulldoze_dezone_cleanup.lua: what removing things costs and what it leaves behind.
--   zone_dezone_rezone_cost: a box zoned (the zone tool charges its cost at once), dezoned (zone 0) and zoned
--     again while paused; the funds change of each step, then one month;
--   demolish_command_not_charged: the Demolish command over a stretch of road, of pipe and of power line; the
--     command answers a cost but, like the original's, does not take it from the funds (only the bulldozer tool's
--     mouse-up charges it), so every funds change must be zero;
--   powerline_cut_isolates_block: homes in two blocks with three empty rows between them; a power line across the
--     gap carries the plant's power to the south block until it is demolished in month 2; laid again in month 4;
--   pipe_trunk_cut: the water reaches the homes through one trunk pipe beside them; a stretch of it is demolished
--     in month 3 and laid again in month 5.
--   Each month records the snapshot (powered/unpowered, watered/unwatered, the power and water grids, lots), the
--   funds and the buildings of the blocks.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_bulldoze_dezone_cleanup.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- PlaceNetwork whose answer is only recorded (a refusal is the original's answer, compared like any value).
local function try_net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", NET_NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  value(tag, tostring(st) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  return st == 0
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.north", count("Building", 12, 16, 15, 30))
  value(tag .. ".buildings.south", count("Building", 12, 34, 15, 44))
  if s then expect(snapnum(s, "pop") >= 0, tag .. ": negative population") end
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

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  return true
end

-- A Demolish of a box with its status, answered cost and the funds change.
local function cut(x1, z1, x2, z2, tag)
  local f0 = play_funds()
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  value(tag, tostring(st) .. " " .. tostring(cost))
  if f0 ~= nil then value(tag .. ".funds_change", (play_funds() or f0) - f0) end
  value(tag .. ".network_left", count("Network", x1, z1, x2, z2))
  return st
end

main(function()
  case("rosetta_bulldoze_dezone_cleanup.zone_dezone_rezone_cost", function()
    if not fresh() then return end
    step_net("Road", 11, 16, 11, 50, "road")
    look("m0")
    costed("PlaceZone", 1, 12, 16, 15, 30)
    look("zoned")
    local f0 = play_funds()
    local st, cost = call("PlaceZone", 0, 12, 16, 15, 30)
    frames(2)
    value("dezone", tostring(st) .. " " .. tostring(cost))
    if f0 ~= nil then value("dezone.funds_change", (play_funds() or f0) - f0) end
    look("dezoned")
    costed("PlaceZone", 2, 12, 16, 15, 30)
    look("rezoned")
    run_months(1, 1)
    leave_city()
  end)

  case("rosetta_bulldoze_dezone_cleanup.demolish_command_not_charged", function()
    if not fresh() then return end
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 50, "road")
    step_net("Pipe", 16, 16, 16, 30, "pipe")
    step_net("PowerLine", 8, 18, 8, 26, "powerline")
    look("m0")
    uncharged("Demolish", 11, 44, 11, 50, "None")
    uncharged("Demolish", 16, 20, 16, 24, "None")
    uncharged("Demolish", 8, 20, 8, 22, "None")
    look("demolished")
    value("left.road", count("Network", 11, 44, 11, 50))
    value("left.powerline", count({ "Network", "PowerPole", "PowerLine" }, 8, 20, 8, 22))
    run_months(1, 1)
    leave_city()
  end)

  case("rosetta_bulldoze_dezone_cleanup.powerline_cut_isolates_block", function()
    if not fresh() then return end
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 30, "zone.R.north")
    step_zone(1, 12, 34, 15, 44, "zone.R.south")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    try_net("PowerLine", 14, 31, 14, 33, "line")
    look("m0")
    if not run_months(1, 2) then return end
    cut(14, 31, 14, 33, "line.cut")
    look("cut")
    if not run_months(3, 4) then return end
    try_net("PowerLine", 14, 31, 14, 33, "line.relaid")
    look("relaid")
    run_months(5, 6)
    leave_city()
  end)

  case("rosetta_bulldoze_dezone_cleanup.pipe_trunk_cut", function()
    if not fresh() then return end
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(2, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_lot("tower", 13, 15, 0, "tower")
    -- The tower's row carries the water east to the trunk at x = 16, which runs beside the homes.
    try_net("Pipe", 13, 15, 16, 15, "pipe.feed")
    try_net("Pipe", 16, 15, 16, 44, "pipe.trunk")
    look("m0")
    if not run_months(1, 3) then return end
    cut(16, 26, 16, 28, "trunk.cut")
    look("cut")
    if not run_months(4, 5) then return end
    try_net("Pipe", 16, 26, 16, 28, "trunk.relaid")
    look("relaid")
    run_months(6, 7)
    leave_city()
  end)
end)
