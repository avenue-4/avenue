-- scenarios/diff/rosetta_water_dry_to_wet.lua: a pipe network that changes shape while the town grows, so lots
--   move between dry and watered. The plumbing simulator waters the cells near a pipe that a source feeds; a source
--   with no pipe to the network, or a pipe cut off from every source, waters nothing beyond itself.
--   partial_then_full_pipe: a tower and a pipe under the north half of the homes only; the pipe reaches the south
--     half in month 3;
--   isolated_pump_then_joined: a pumping station with a four-cell gap between it and the pipe under the homes; the
--     gap is closed in month 2;
--   tower_swapped_for_pump: a tower feeds the town for three months, is demolished, and a pumping station takes its
--     cell (the pipe under it is laid again; the answer is recorded);
--   parallel_pipe_redundancy: two parallel pipes beside the homes linked at both ends; a stretch of one is
--     demolished in month 3 (the other still carries the water), and laid again in month 5.
--   Each month records the snapshot (capacity, consumption, pipes, watered/unwatered, lots by state, the water
--   grid), the funds and the buildings of the north and south halves of the homes.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_water_dry_to_wet.lua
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
  value(tag .. ".buildings.north", count("Building", 12, 16, 15, 29))
  value(tag .. ".buildings.south", count("Building", 12, 30, 15, 44))
  if s then expect(snapnum(s, "water_used") >= 0, tag .. ": negative water consumption") end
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

-- Coal plant, road x = 11, medium-density homes east of it (water lets them grow past the first stage), light
-- industry west of it; no water yet.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(2, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

main(function()
  case("rosetta_water_dry_to_wet.partial_then_full_pipe", function()
    if not town() then return end
    step_lot("tower", 13, 15, 0, "tower")
    step_net("Pipe", 13, 15, 13, 26, "pipe.north")
    look("m0")
    if not run_months(1, 3) then return end
    local before = snapnum(PLAY.last, "pipes")
    step_net("Pipe", 13, 27, 13, 44, "pipe.south")
    local s = look("extended")
    if s then expect(snapnum(s, "pipes") >= before, "the pipe count fell when the pipe was extended") end
    run_months(4, 6)
    leave_city()
  end)

  case("rosetta_water_dry_to_wet.isolated_pump_then_joined", function()
    if not town() then return end
    step_lot("pump", 13, 15, 0, "pump")
    step_net("Pipe", 13, 20, 13, 44, "pipe.homes")
    look("m0")
    if not run_months(1, 2) then return end
    step_net("Pipe", 13, 15, 13, 20, "pipe.link")
    look("joined")
    if not run_months(3, 5) then return end
    expect(snapnum(PLAY.last, "water_cap") > 0, "no water capacity once the pump was joined to the pipe")
    leave_city()
  end)

  case("rosetta_water_dry_to_wet.tower_swapped_for_pump", function()
    if not town() then return end
    step_lot("tower", 13, 15, 0, "tower")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    look("m0")
    if not run_months(1, 3) then return end
    expect(step_demolish(13, 15, 13, 15, "demolish.tower"), "Demolish of the water tower")
    value("tower.left", count("Building", 13, 15, 13, 15))
    look("no_source")
    step_lot("pump", 13, 15, 0, "pump")
    try_net("Pipe", 13, 15, 13, 17, "pipe.relay")
    look("pump")
    run_months(4, 6)
    leave_city()
  end)

  case("rosetta_water_dry_to_wet.parallel_pipe_redundancy", function()
    if not town() then return end
    step_lot("tower", 13, 15, 0, "tower")
    -- The tower's row (z = 15) carries the water east to two parallel pipes at x = 16 and 17, linked at both ends.
    try_net("Pipe", 13, 15, 17, 15, "pipe.feed")
    try_net("Pipe", 16, 15, 16, 44, "pipe.a")
    try_net("Pipe", 17, 15, 17, 44, "pipe.b")
    try_net("Pipe", 16, 44, 17, 44, "pipe.link")
    look("m0")
    if not run_months(1, 3) then return end
    local f0 = play_funds()
    local st, cost = call("Demolish", 16, 26, 16, 30, "None")
    frames(3)
    value("cut", tostring(st) .. " " .. tostring(cost))
    if f0 ~= nil then value("cut.funds", f0 - (play_funds() or f0)) end
    look("cut")
    if not run_months(4, 5) then return end
    try_net("Pipe", 16, 26, 16, 30, "pipe.relaid")
    look("relaid")
    run_months(6, 7)
    leave_city()
  end)
end)
