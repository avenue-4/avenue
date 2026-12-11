-- scenarios/golden/wind_turbine_spin.lua: the wind power plant of wind_turbine.lua (Up2x1_WindPower,
-- lot IID 0x8a32e4cb, on a new small Timbuktu city), shot several times in a row at zoom 4, in the
-- original and in the port (tools/sc4golden.py), so the blades' motion is visible (B0394: the owner
-- saw them still). Paused after the placement: only the animation runs.
-- Shots: spin1..spin12, 10 frames apart.
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local WIND = tonumber("8a32e4cb", 16)

main(function()
  case("golden.wind_turbine_spin", function()
    if not open_region("Timbuktu") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = new_city("small")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    must("SetCityEstablished", true)
    frames(5)
    value("wind.status", call("PlaceLot", WIND, 32, 32, 0, false, false))
    frames(10)
    call("SetViewTarget", "cell", 32, 32)
    for _ = 1, 4 do call("ZoomIn") frames(3) end
    call("SetViewTarget", "cell", 32, 32)
    frames(60)
    for k = 1, 12 do
      frames(10)
      sc4test.shot("spin" .. k)
    end
    leave_city()
  end)
end)
