-- scenarios/diff/sim_d11_congestion.lua: one road carrying a whole town versus the same town with a
-- second parallel road.
--   Every trip of a zone is routed over the cheapest path; when a single street is the only link, its
--   per-tile trip capacity fills up and the congestion value of its tiles rises month after month,
--   which slows the commute. A second route lets the path finder split the trips. The snapshot
--   traffic/commute fields over 10 months therefore differ between the cases.
-- Cases: one street for three large zones; the same with a second street; the single link upgraded
-- to an avenue after 4 months (the congestion should drop from then on).
-- Run: tools/sc4diff.py scenarios/diff/sim_d11_congestion.lua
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
  "sim_d11_congestion.single_street",
  "sim_d11_congestion.second_street",
  "sim_d11_congestion.upgrade",
})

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


local function base()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Street", 11, 16, 11, 60, "net.main")
  step_zone(1, 12, 16, 15, 45, "zone.res")
  step_zone(4, 12, 46, 15, 58, "zone.com")
  step_zone(8, 7, 16, 10, 58, "zone.ind")
  step_net("Pipe", 13, 15, 13, 58, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("sim_d11_congestion.single_street", function()
    if not base() then return end
    snapshot("m0")
    if not months_run(10) then return end
    leave_city()
  end)
  case("sim_d11_congestion.second_street", function()
    if not base() then return end
    step_net("Street", 16, 16, 16, 58, "net.second")
    step_net("Street", 11, 59, 16, 59, "net.link")
    snapshot("m0")
    if not months_run(10) then return end
    leave_city()
  end)
  case("sim_d11_congestion.upgrade", function()
    if not base() then return end
    snapshot("m0")
    if not months_run(4) then return end
    step_net("Avenue", 11, 16, 11, 60, "net.upgrade")
    snapshot("up")
    local k = 5
    while k <= 10 do
      if not advance_month() then fail_at(1, "the date did not move in month " .. k) return end
      snapshot("m" .. k)
      value("m" .. k .. ".funds", play_funds())
      k = k + 1
    end
    leave_city()
  end)
end)
