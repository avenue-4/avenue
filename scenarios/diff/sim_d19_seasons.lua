-- scenarios/diff/sim_d19_seasons.lua: the calendar seasons over fourteen months.
--   The weather simulator keeps the current season and the month inside it, updates temperature
--   and moisture weekly and monthly, and the flora simulator reacts to the season. Neither should
--   change money rules, but the dates, the funds and the city numbers recorded over a full year
--   plus two months (so every season is crossed and the year rolls over) show whether the two
--   simulators disturb the rest of the simulation. The cases play an empty city and a growing city.
-- Run: tools/sc4diff.py scenarios/diff/sim_d19_seasons.lua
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
original_gate({ "sim_d19_seasons.empty_year", "sim_d19_seasons.growing_year" })

local function run(build, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  build()
  snapshot("m0")
  value("m0.funds", play_funds())
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return
    end
    snapshot("m" .. k)
    value("m" .. k .. ".funds", play_funds())
    k = k + 1
  end
  leave_city()
end

main(function()
  case("sim_d19_seasons.empty_year", function()
    run(function() end, 14)
  end)
  case("sim_d19_seasons.growing_year", function()
    run(function()
      step_lot("coal", 9, 12, 0, "plant")
      step_net("Road", 11, 16, 11, 50, "net")
      step_zone(2, 7, 16, 10, 40, "zone.res")
      step_zone(4, 12, 16, 15, 44, "zone.com")
      step_net("Pipe", 13, 15, 13, 44, "pipe")
      step_lot("tower", 13, 15, 0, "tower")
    end, 14)
  end)
end)
