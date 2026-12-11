-- scenarios/diff/sim_d10_utilities.lua: what growth needs from power and water.
--   The building development simulator asks the power simulator whether the cell is powered before
--   it builds there; the tract and lot developers also hold the plumbing simulator. How water
--   changes growth is recorded, not asserted. The cases take the same residential zone with water
--   only, power only, and neither, and a fourth where the pipes are laid after 4 months so the zone
--   starts to grow late.
-- Run: tools/sc4diff.py scenarios/diff/sim_d10_utilities.lua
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
  "sim_d10_utilities.water_only",
  "sim_d10_utilities.power_only",
  "sim_d10_utilities.neither",
  "sim_d10_utilities.late_water",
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
  case("sim_d10_utilities.water_only", function()
    run({ net = "Road", power = false, water = true, right = 1, left = 8 }, 8)
  end)
  case("sim_d10_utilities.power_only", function()
    run({ net = "Road", power = true, water = false, right = 1, left = 8 }, 8)
  end)
  case("sim_d10_utilities.neither", function()
    run({ net = "Road", power = false, water = false, right = 1, left = 8 }, 6)
  end)
  case("sim_d10_utilities.late_water", function()
    if not build({ net = "Road", power = true, water = false, right = 1, left = 8 }) then return end
    snapshot("m0")
    local k = 1
    while k <= 8 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        return
      end
      snapshot("m" .. k)
      value("m" .. k .. ".funds", play_funds())
      if k == 4 then
        step_net("Pipe", 13, 15, 13, 44, "pipe")
        step_lot("tower", 13, 15, 0, "tower")
        snapshot("piped")
      end
      k = k + 1
    end
    leave_city()
  end)
end)
