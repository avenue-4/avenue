-- sim_d15_commercial: commercial zones at each density beside a powered, watered road.
--   The commercial simulator grows shops and offices only where there is demand, which depends on
--   the residential population that supplies customers and workers. So each case pairs a
--   commercial zone (4 low, 5 medium, 6 high density) with a residential zone on the other side
--   of the road, and compares the funds, population, jobs, lot states and demand each month.
--   One case leaves the water out to compare how the missing utility holds back growth.
-- Run: tools/sc4diff.py scenarios/diff/sim_d15_commercial.lua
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
  "sim_d15_commercial.low_density",
  "sim_d15_commercial.medium_density",
  "sim_d15_commercial.high_density",
  "sim_d15_commercial.no_water",
})

-- Layout: coal plant on 9..12 x 12..15, a road running south from z = 16 at x = 11 (the plant
-- touches its first cell). opt.left / opt.right are the zone types laid on either side of the
-- road; opt.water adds a pipe line and a water tower beside the right-hand zone.
local function run(opt, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "net")
  if opt.left then step_zone(opt.left, 7, 16, 10, opt.depth or 40, "zone.left") end
  if opt.right then step_zone(opt.right, 12, 16, 15, opt.depth or 44, "zone.right") end
  if opt.water then
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
  end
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
  case("sim_d15_commercial.low_density", function()
    run({ right = 4, left = 1, water = true }, 10)
  end)
  case("sim_d15_commercial.medium_density", function()
    run({ right = 5, left = 2, water = true }, 10)
  end)
  case("sim_d15_commercial.high_density", function()
    run({ right = 6, left = 3, water = true }, 10)
  end)
  case("sim_d15_commercial.no_water", function()
    run({ right = 4, left = 1, water = false }, 8)
  end)
end)
