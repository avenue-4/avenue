-- scenarios/diff/sim_d11_no_road.lua: zones that have no road link.
--   A zone cell only develops when a network of a type that carries traffic touches it, and a
--   building only stays occupied when its trips find a path to a destination. Without a road the
--   zone stays empty (no lots, no population, no commute). A dirt road or a rail line does not give
--   the zone a street connection, and a zone cut off from the rest of the town by a gap in the road
--   grows but cannot send its trips to the other side.
-- Cases: zones with no road at all; zone beside only a rail line; two zone blocks on one road with
-- a gap (the gap is filled after 4 months).
-- Run: tools/sc4diff.py scenarios/diff/sim_d11_no_road.lua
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
original_gate({ "sim_d11_no_road.no_network", "sim_d11_no_road.rail_only", "sim_d11_no_road.gap" })

local function months_run(n)
  local k = 1
  while k <= n do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    snapshot("m" .. k)
    value("m" .. k .. ".funds", play_funds())
    k = k + 1
  end
  return true
end


main(function()
  case("sim_d11_no_road.no_network", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_zone(1, 12, 16, 15, 30, "zone.res")
    step_zone(8, 7, 16, 10, 30, "zone.ind")
    snapshot("m0")
    if not months_run(8) then return end
    leave_city()
  end)
  case("sim_d11_no_road.rail_only", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Rail", 11, 16, 11, 40, "net.rail")
    step_zone(1, 12, 16, 15, 30, "zone.res")
    step_zone(8, 7, 16, 10, 30, "zone.ind")
    snapshot("m0")
    if not months_run(8) then return end
    leave_city()
  end)
  case("sim_d11_no_road.gap", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 30, "net.north")
    step_net("Road", 11, 34, 11, 50, "net.south")
    step_zone(1, 12, 16, 15, 30, "zone.res")
    step_zone(8, 7, 36, 10, 50, "zone.ind")
    step_net("Pipe", 13, 15, 13, 30, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    snapshot("m0")
    if not months_run(4) then return end
    step_net("Road", 11, 31, 11, 33, "net.fill")
    snapshot("filled")
    local k = 5
    while k <= 8 do
      if not advance_month() then fail_at(1, "the date did not move in month " .. k) return end
      snapshot("m" .. k)
      value("m" .. k .. ".funds", play_funds())
      k = k + 1
    end
    leave_city()
  end)
end)
