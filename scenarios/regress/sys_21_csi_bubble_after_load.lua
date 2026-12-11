-- scenarios/regress/sys_21_csi_bubble_after_load.lua: the city situation indicator (the blue car
-- bubble over the city) once London/Kensington has loaded and settled, paused (B0355).
--
-- Behaviour: after the load settles, the situation manager tracks at least one drivable
-- automaton for a current situation of the situations advisor (advisor 29), and indicators are
-- shown; the dispatch vehicle view then draws its bubble over that automaton every frame.
-- Why: the original's picture of the same steps (scenarios/golden/city_views.lua, shot "city")
-- shows one car bubble: cSC4CitySituationManager tracks a situation's automaton on the dispatch
-- view as tracker type 4 (TrackAutomaton) when a situation advice is current, and
-- cSC4DispatchVehicleView::Update draws every tracked indicator. Port only: the original's test
-- library has no `csi` entry, so the comparison with the original is the golden picture.
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

main(function()
  case("regress.csi_bubble_after_load", function()
    if not port_has("csi") then return skip("no csi entry") end
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    frames(30)
    local advices, tracked, max_csi, visible = port("csi")
    value("csi", tostring(advices) .. " " .. tostring(tracked) .. " " .. tostring(max_csi) .. " " .. tostring(visible))
    expect((tonumber(advices) or 0) >= 1, "the situations advisor has no current advice")
    expect((tonumber(tracked) or 0) >= 1, "the situation manager tracks no automaton: no car bubble")
    expect_eq(visible, 1, "city situation indicators shown")
    leave_city()
  end)
end)
