-- scenarios/diff/sim_d19_industry_parks.lua: green space beside dirty industry.
--   The original keeps air pollution per cell, produced by industrial buildings, and trees and
--   parks lower it in their neighbourhood; the pollution then lowers land value and the quality of
--   life of the lots around. Flora is also grown monthly by the flora simulator, which drops seeds
--   next to existing trees (so a city's tree cover changes over the months by itself). The cases
--   compare the land value, the quality indexes, the crime and the population of the same
--   industrial road with different amounts of park lots (flower garden and greens, standing in for
--   planted green) next to it, and of homes placed next to the industry.
-- Run: tools/sc4diff.py scenarios/diff/sim_d19_industry_parks.lua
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
  "sim_d19_industry_parks.bare",
  "sim_d19_industry_parks.parks_between",
  "sim_d19_industry_parks.parks_far",
  "sim_d19_industry_parks.industry_only",
})

-- Layout: coal plant on 9..12 x 12..15; a road south from z = 16 at x = 11; heavy industry on the
-- right (x 12..15), residential on the left (x 7..10); pipe and tower on the right for water.
local function base(opt)
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "net")
  step_zone(9, 12, 16, 15, 44, "zone.ind")
  if opt.homes then step_zone(2, 7, 16, 10, 40, "zone.homes") end
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
end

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
  case("sim_d19_industry_parks.bare", function()
    run(function() base({ homes = true }) end, 10)
  end)
  case("sim_d19_industry_parks.parks_between", function()
    run(function()
      base({ homes = true })
      step_lot("park", 9, 30, 0, "park.a")
      step_lot("park", 9, 34, 0, "park.b")
      -- Cell 10,38 is taken once the homes are zoned (the original answers 2 there).
      step_lot("park_small", 9, 26, 0, "park.c")
    end, 10)
  end)
  case("sim_d19_industry_parks.parks_far", function()
    run(function()
      base({ homes = true })
      step_lot("park", 1, 18, 0, "park.far.a")
      step_lot("park", 1, 24, 0, "park.far.b")
    end, 10)
  end)
  case("sim_d19_industry_parks.industry_only", function()
    run(function()
      base({})
      step_lot("park_small", 10, 20, 0, "park.a")
      step_lot("park_small", 10, 26, 0, "park.b")
    end, 10)
  end)
end)
