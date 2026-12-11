-- scenarios/diff/hunt_sim_first_commute.lua: the day a job lot across the road becomes a commute destination.
--   In the clean runs of sim_d11_congestion.single_street and sim_d10_industry.light_watered the first
--   value that differs (month 2) is the trip length of the residential lot right across the road from
--   the first industrial lots: the original records one road step, the port zero steps (the start cell
--   itself was accepted because the job lot facing it already had free capacity and its destination
--   flag set). A trip keeps its destination when it is re-routed, so that one early difference lasts
--   for months. This file plays the single_street town to day 10 of month 1 like the source case and
--   then takes a snapshot every 2 days until day 10 of month 3, so the dumps (lot states, trip length,
--   job and population grids) show on which day the two binaries first disagree and what the lots
--   looked like the day before. The cases:
--     street: the single_street layout (street, residential east, commercial south-east, industry west);
--     road: the same town on a road;
--     no_commerce: the street town without the commercial zone (only industrial jobs).
--   Every case is meant to be compared alone (drill one case per process); the first is the clean one.
-- Run: tools/sc4diff.py scenarios/diff/hunt_sim_first_commute.lua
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
original_gate({ "hunt_sim_first_commute.street", "hunt_sim_first_commute.road", "hunt_sim_first_commute.no_commerce" })

-- Coal plant on 9..12 x 12..15, one network along x 11 from z 16 to 60, low-density residential
-- on x 12..15 z 16..45, commercial on x 12..15 z 46..58, industry on x 7..10 z 16..58, a pipe along
-- x 13 and a water tower at 13,15.
local function town(kind, commerce)
  step_lot("coal", 9, 12, 0, "plant")
  step_net(kind, 11, 16, 11, 60, "net.main")
  step_zone(1, 12, 16, 15, 45, "zone.res")
  if commerce then step_zone(4, 12, 46, 15, 58, "zone.com") end
  step_zone(8, 7, 16, 10, 58, "zone.ind")
  step_net("Pipe", 13, 15, 13, 58, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
end

-- One month the source case's way, then 2-day steps until day 10 of the month after next.
local function run(kind, commerce)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  town(kind, commerce)
  snapshot("m0")
  if not advance_month() then
    fail_at(1, "the date did not move in month 1")
    return
  end
  snapshot("m1")
  local y0, m0 = sim_date()
  if y0 == nil then return end
  local stop = y0 * 12 + m0 + 2
  local i = 1
  while i <= 40 do
    call("SimSpeedFast")
    local ok = days(2)
    call("SimSpeedPause")
    if not ok then
      fail_at(1, "the date did not move in step " .. i)
      return
    end
    local y, m, d = sim_date()
    local tag = "d" .. i
    value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
    snapshot(tag)
    value(tag .. ".bld.res", count("Building", 12, 16, 15, 45))
    value(tag .. ".bld.ind", count("Building", 7, 16, 10, 58))
    if y == nil or y * 12 + m > stop or (y * 12 + m == stop and (d or 99) >= 10) then break end
    i = i + 1
  end
  leave_city()
end

main(function()
  case("hunt_sim_first_commute.street", function() run("Street", true) end)
  case("hunt_sim_first_commute.road", function() run("Road", true) end)
  case("hunt_sim_first_commute.no_commerce", function() run("Street", false) end)
end)
