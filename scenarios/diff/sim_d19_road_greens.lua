-- scenarios/diff/sim_d19_road_greens.lua: parks along busy roads.
--   Traffic on a road adds to the air pollution of the cells next to it in the original, and green
--   cells absorb part of it; land value and the quality of life of the lots on the road follow
--   from the pollution. The cases lay the same residential and commercial road with no green, with
--   a row of small parks along it, and with large parks at the end, over a year (the flora
--   simulator also changes the natural tree cover month by month).
-- Run: tools/sc4diff.py scenarios/diff/sim_d19_road_greens.lua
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
original_gate({
  "sim_d19_road_greens.road_bare",
  "sim_d19_road_greens.road_small_parks",
  "sim_d19_road_greens.street_large_parks",
})

local function base(net)
  step_lot("coal", 9, 12, 0, "plant")
  step_net(net, 11, 16, 11, 50, "net")
  step_zone(2, 7, 16, 10, 40, "zone.res")
  step_zone(4, 12, 16, 15, 44, "zone.com")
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
  case("sim_d19_road_greens.road_bare", function()
    run(function() base("Road") end, 12)
  end)
  case("sim_d19_road_greens.road_small_parks", function()
    run(function()
      base("Road")
      -- Cell 9,18 is taken once the zone is laid (the original answers 2 there), so the row starts at z 22.
      step_lot("park_small", 9, 22, 0, "park.a")
      step_lot("park_small", 9, 26, 0, "park.b")
      step_lot("park_small", 9, 30, 0, "park.c")
      step_lot("park_small", 9, 34, 0, "park.d")
    end, 12)
  end)
  case("sim_d19_road_greens.street_large_parks", function()
    run(function()
      base("Street")
      step_lot("park", 4, 36, 0, "park.a")
      step_lot("park", 4, 40, 0, "park.b")
    end, 12)
  end)
end)
