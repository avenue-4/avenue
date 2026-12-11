-- scenarios/diff/hunt_adv_park_funding.lua: park funding, the mayor rating's park map and growth.
--   Every park spreads a park effect around it into the aura simulator's park effect grid. Once a
--   month the aura simulator starts a new cycle; its first step builds the park map from that grid,
--   scaling every positive value by the parks department's funding (negative values are kept), and
--   the cycle then advances a step at a time on the daily and idle messages. The growth developer
--   reads the park map (and the landmark map and transient aura) as terms of the desirability of
--   each cell, so a funding cut lowers residential desirability around the parks from the day the
--   new park map is built. Population, buildings and land value therefore show both the scaling
--   and the day in the month the aura cycle reaches its park step.
-- Cases (the first is the clean one: later cases start from a different random state):
--   cut: a belt of six small parks beside the homes, parks funded at 0 from the start.
--   full: the same belt at full funding.
--   late_cut: full funding for three months, then 0.
-- Values: a snapshot each month and the buildings standing in the residential zone.
-- Run: tools/sc4diff.py scenarios/diff/hunt_adv_park_funding.lua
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
  "hunt_adv_park_funding.cut",
  "hunt_adv_park_funding.full",
  "hunt_adv_park_funding.late_cut",
})

local PARKS = tonumber("8a4260a6", 16)

-- Coal plant, road x=11, residential zone east of it, industrial zone west, parks along x=16.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  local z = 8
  while z <= 38 do
    step_lot("park_small", 16, z, 0, "park" .. z)
    z = z + 6
  end
end

local function month_values(tag)
  snapshot(tag)
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
end

-- `months` game months; parks funding set to `later` once `switch` months have passed.
local function play(name, first, later, switch, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    step_funding({ PARKS }, first, "parks")
    month_values("m00")
    local k = 1
    while k <= months do
      if not advance_month() then note("month " .. k .. " did not complete") break end
      month_values(string.format("m%02d", k))
      if k == switch then step_funding({ PARKS }, later, "parks_later") end
      k = k + 1
    end
    leave_city()
  end)
end

main(function()
  play("hunt_adv_park_funding.cut", 0, 0, 0, 8)
  play("hunt_adv_park_funding.full", 1, 1, 0, 8)
  play("hunt_adv_park_funding.late_cut", 1, 0, 3, 8)
end)
