-- scenarios/diff/hunt_sim_commute_split.lua: path searches that find nothing.
--   A trip whose search finds no destination explores every reachable network cell within the
--   maximum trip length before it gives up, so these are the longest searches the traffic simulator
--   runs, the only ones likely to reach the path finder's work-time limit (checked against the clock
--   every 1024 steps of an adaptive counter) and to be resumed in a later time slice. Industrial
--   lots start freight trips toward the city's edge connections; a new city has none, so every
--   freight search fails. Commute searches fail too when the homes cannot reach any job. The cases:
--     apart: homes on one road, industry on a second road that is not connected to the first (all
--       commutes and all freight trips fail);
--     joined: the same town with a road joining the two (commutes succeed, freight still fails);
--     industry_alone: only the industrial road and zone (freight trips only, no commuters).
--   The power reaches the industrial zone through a power line in every case. Each month records the
--   frames needed to reach day 10 of the next month (a clock-read probe).
--   Every case is meant to be compared alone (drill one case per process); the first is the clean one.
-- Run: tools/sc4diff.py scenarios/diff/hunt_sim_commute_split.lua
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
original_gate({ "hunt_sim_commute_split.apart", "hunt_sim_commute_split.joined", "hunt_sim_commute_split.industry_alone" })

-- Coal plant on 9..12 x 12..15. Homes: road x 11 (z 16..40) with low-density residential on
-- x 7..10. Industry: a power line along z 15 from the plant to x 23, road x 22 (z 16..40) with light
-- industry on x 23..26, a pipe under the industry from the water tower at 24,15.
local function town(homes, join)
  step_lot("coal", 9, 12, 0, "plant")
  if homes then
    step_net("Road", 11, 16, 11, 40, "road.res")
    step_zone(1, 7, 16, 10, 40, "zone.res")
  end
  step_net("PowerLine", 13, 15, 23, 15, "line")
  step_net("Road", 22, 16, 22, 40, "road.ind")
  step_zone(8, 23, 16, 26, 40, "zone.ind")
  step_net("Pipe", 24, 15, 24, 40, "pipe")
  step_lot("tower", 24, 15, 0, "tower")
  if join then step_net("Road", 11, 41, 22, 41, "road.join") end
end

-- advance_month with a frame count: runs at the play speed until day 10 of the next month and
-- records the frames to the month change and to day 10.
local function month_counted(k)
  local y0, m0 = sim_date()
  if y0 == nil then return false end
  local start = y0 * 12 + m0
  call("SimSpeedFast")
  local n = 0
  local first = nil
  while n < 30000 do
    frames(2)
    n = n + 2
    local y, m, d = sim_date()
    if y ~= nil and y * 12 + m > start then
      if first == nil then first = n end
      if y * 12 + m > start + 1 or (d or 99) >= 10 then break end
    end
  end
  call("SimSpeedPause")
  value("m" .. k .. ".frames_to_month", first or -1)
  value("m" .. k .. ".frames", n)
  return first ~= nil
end

local function run(homes, join, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  town(homes, join)
  snapshot("m0")
  value("m0.funds", play_funds())
  local k = 1
  while k <= months do
    if not month_counted(k) then
      fail_at(1, "the date did not move in month " .. k)
      return
    end
    snapshot("m" .. k)
    value("m" .. k .. ".funds", play_funds())
    value("m" .. k .. ".bld.res", count("Building", 7, 16, 10, 40))
    value("m" .. k .. ".bld.ind", count("Building", 23, 16, 26, 40))
    k = k + 1
  end
  leave_city()
end

main(function()
  case("hunt_sim_commute_split.apart", function() run(true, false, 6) end)
  case("hunt_sim_commute_split.joined", function() run(true, true, 6) end)
  case("hunt_sim_commute_split.industry_alone", function() run(false, false, 6) end)
end)
