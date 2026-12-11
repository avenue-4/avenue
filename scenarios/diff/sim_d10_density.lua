-- scenarios/diff/sim_d10_density.lua: residential and commercial zones at each density.
--   The zone type (and so the density) of a zone decides which buildings may be built on it: the
--   building development simulator only builds a building that fits the zone type of the cell, and
--   keeps demand per zone type. The cases record the lot states and the population per density on
--   the same road, power and water. Residential is compared at medium and high density; commercial
--   at low and high density (zone numbers: R 1..3, C 4..6, low to high).
-- Run: tools/sc4diff.py scenarios/diff/sim_d10_density.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({
  "sim_d10_density.res_medium",
  "sim_d10_density.res_high",
  "sim_d10_density.com_low",
  "sim_d10_density.com_high",
})

-- Layout of the growth scenarios: coal plant on 9..12 x 12..15; the street network runs south from
-- z = 16 at x = 11 (the plant touches its first cell); zones are laid beside it. With `opt.power`
-- the plant is placed; with `opt.water` a pipe line and a water tower are placed under/next to the
-- zone. Zones conduct power to their neighbours, pipes carry water only along their own cells.
local function build(opt)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  if opt.power then step_lot("coal", 9, 12, 0, "plant") end
  step_net(opt.net or "Road", 11, 16, 11, 50, "net")
  local x1, x2 = 12, 15
  if opt.net == "Avenue" then x1, x2 = 13, 16 end
  if opt.left then step_zone(opt.left, 7, 16, 10, 40, "zone.left") end
  if opt.right then step_zone(opt.right, x1, 16, x2, 44, "zone.right") end
  if opt.water then
    step_net("Pipe", x1 + 1, 15, x1 + 1, 44, "pipe")
    step_lot("tower", x1 + 1, 15, 0, "tower")
  end
  return true
end

local function run(opt, months)
  if not build(opt) then return end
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
  case("sim_d10_density.res_medium", function()
    run({ net = "Road", power = true, water = true, right = 2, left = 8 }, 10)
  end)
  case("sim_d10_density.res_high", function()
    run({ net = "Road", power = true, water = true, right = 3, left = 8 }, 10)
  end)
  case("sim_d10_density.com_low", function()
    run({ net = "Road", power = true, water = true, right = 4, left = 1 }, 10)
  end)
  case("sim_d10_density.com_high", function()
    run({ net = "Road", power = true, water = true, right = 6, left = 1 }, 10)
  end)
end)
