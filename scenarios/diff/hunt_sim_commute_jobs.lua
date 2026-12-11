-- scenarios/diff/hunt_sim_commute_jobs.lua: which job side makes a growing town leave the original.
--   In the original-vs-port runs so far, the first value of a growing town that differs is the
--   traffic simulator's trip-length map (months 2 to 4), and every first case that diverges there
--   has an industrial zone; towns with only residential, or residential and commercial zones, match
--   for 12 months. The traffic simulator sends each residential trip to the nearest lot that still
--   has free job capacity of the trip's kind, first come first served in the order of its lot list,
--   so the result depends on how scarce the jobs are, and industrial lots also start freight trips
--   that search the whole network. These cases keep the same residential strip beside one road and
--   change only the job side:
--     industry_scarce: a small light-industry zone, far fewer jobs than workers (capacity contention);
--     commerce_scarce: the same small zone as commercial (no freight trips);
--     industry_ample: a large light-industry zone and a small residential zone (no contention).
--   Each month also records how many frames the game needed to reach day 10 of the next month: the
--   date moves with the virtual clock, so a different number of clock reads inside the simulation
--   (time-sliced traffic work, path searches) shows there even before a grid differs.
--   Every case is meant to be compared alone (drill one case per process); the first is the clean one.
-- Run: tools/sc4diff.py scenarios/diff/hunt_sim_commute_jobs.lua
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
  "hunt_sim_commute_jobs.industry_scarce",
  "hunt_sim_commute_jobs.commerce_scarce",
  "hunt_sim_commute_jobs.industry_ample",
})

-- Coal plant on 9..12 x 12..15, a road south from z 16 at x 11 (the plant touches its first cell),
-- the residential zone on the west side, the job zone on the east side, a pipe under the job zone
-- and a water tower at its north end.
local function town(res_x1, res_z2, job_zone, job_x2, job_z2)
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "net")
  step_zone(1, res_x1, 16, 10, res_z2, "zone.res")
  step_zone(job_zone, 12, 16, job_x2, job_z2, "zone.jobs")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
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

local function run(build, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  build()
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
    value("m" .. k .. ".bld.jobs", count("Building", 12, 16, 15, 44))
    k = k + 1
  end
  leave_city()
end

main(function()
  case("hunt_sim_commute_jobs.industry_scarce", function()
    run(function() town(7, 40, 8, 13, 24) end, 8)
  end)
  case("hunt_sim_commute_jobs.commerce_scarce", function()
    run(function() town(7, 40, 4, 13, 24) end, 8)
  end)
  case("hunt_sim_commute_jobs.industry_ample", function()
    run(function() town(9, 24, 8, 15, 44) end, 8)
  end)
end)
