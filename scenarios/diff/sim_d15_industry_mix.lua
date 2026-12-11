-- sim_d15_industry_mix: dirty, manufacturing and high-tech industry zones beside a road.
--   The industrial simulator splits its demand by industry type: zone 8 grows dirty and
--   manufacturing buildings, zone 9 grows high-tech buildings, which need educated workers and
--   so are slower to appear in a new city. Each case puts one industry zone against a residential
--   zone that supplies the workers, and compares jobs, building counts, funds and demand
--   per month. The side-by-side case lays both industrial types on one road.
-- Run: tools/sc4diff.py scenarios/diff/sim_d15_industry_mix.lua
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
  "sim_d15_industry_mix.dirty_light",
  "sim_d15_industry_mix.hightech",
  "sim_d15_industry_mix.both_sides",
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
  case("sim_d15_industry_mix.dirty_light", function()
    run({ right = 8, left = 1, water = true }, 10)
  end)
  case("sim_d15_industry_mix.hightech", function()
    run({ right = 9, left = 1, water = true }, 10)
  end)
  case("sim_d15_industry_mix.both_sides", function()
    run({ right = 8, left = 9, water = true }, 10)
  end)
end)
