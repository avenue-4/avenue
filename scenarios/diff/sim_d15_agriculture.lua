-- sim_d15_agriculture: agriculture zones and their effect over months.
--   Agriculture (zone 7) grows farms with few jobs; the industrial simulator counts them in its
--   own demand group. The cases compare farms with and without water, and farms next to a
--   residential zone, over a year, recording jobs, building counts and funds each month.
-- Run: tools/sc4diff.py scenarios/diff/sim_d15_agriculture.lua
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
  "sim_d15_agriculture.farm_watered",
  "sim_d15_agriculture.farm_dry",
  "sim_d15_agriculture.farm_beside_homes",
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
  case("sim_d15_agriculture.farm_watered", function()
    run({ right = 7, water = true }, 12)
  end)
  case("sim_d15_agriculture.farm_dry", function()
    run({ right = 7, water = false }, 8)
  end)
  case("sim_d15_agriculture.farm_beside_homes", function()
    run({ right = 7, left = 1, water = true }, 10)
  end)
end)
