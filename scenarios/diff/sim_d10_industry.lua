-- scenarios/diff/sim_d10_industry.lua: industrial and commercial growth.
--   Industrial zones (light 8, heavy 9) and commercial zones are grown by the same building
--   development simulator as residential. The cases record, without asserting why, light industry
--   with and without water, heavy industry on a street, and a mixed commercial and residential road
--   over 12 months.
-- Run: tools/sc4diff.py scenarios/diff/sim_d10_industry.lua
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
  "sim_d10_industry.light_watered",
  "sim_d10_industry.light_dry",
  "sim_d10_industry.heavy_street",
  "sim_d10_industry.mixed_cr",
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
  case("sim_d10_industry.light_watered", function()
    -- B0529/B0538: on the port, the per-step trace of the whole case against the original's (two runs agree on
    -- every step: clock reads, day, hour counters, occupants, funds), so a step more or fewer per game day fails.
    local trace = nil
    if sc4test and sc4test.binary == "port" then trace = port("trace_steps") end
    run({ net = "Road", power = true, water = true, right = 8, left = 1 }, 10)
    if trace then
      local ok, why = port("trace_steps_check",
        SC4L.dir .. "/../evidence/original-steps/sim_d10_industry.light_watered.orig1.T.txt")
      expect(ok, "per-step parity with the original's trace: " .. tostring(why))
    end
  end)
  case("sim_d10_industry.light_dry", function()
    run({ net = "Road", power = true, water = false, right = 8, left = 1 }, 10)
  end)
  case("sim_d10_industry.heavy_street", function()
    run({ net = "Street", power = true, water = true, right = 9, left = 1 }, 10)
  end)
  case("sim_d10_industry.mixed_cr", function()
    run({ net = "Road", power = true, water = true, right = 5, left = 2 }, 12)
  end)
end)
