-- scenarios/golden/city_clouds.lua: the clouds over London/Kensington at the farthest zoom, in the
-- original and in the port (tools/sc4golden.py). The "atmospheric_effects" visual effect holds the
-- "clouds" child, whose five cloudcontroller_cheap particle records (levels 1..3) enter at the two
-- farthest zooms (cSC4EffectsManager::UpdateVisualEffect 0x1005e1850, DoZoomChanged 0x1005ddf00);
-- each controller drives cloudfx_cheap_slave (the puffy cloud particles and their shadow, B0364).
-- Shots:
--   paused   ZoomOut to the farthest zoom, paused, after 300 frames
--   running  the same after the simulation ran 600 frames at the slow speed
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")

main(function()
  case("golden.city_clouds", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    for _ = 1, 5 do call("ZoomOut") frames(3) end
    sc4test.mouse(1000, 20)
    frames(300)
    value("shot_paused", port("shot", "paused"))
    frames(2)
    must("SimSpeedSlow")
    frames(600)
    value("shot_running", port("shot", "running"))
    frames(2)
    must("SimSpeedPause")
    leave_city()
  end)
end)
