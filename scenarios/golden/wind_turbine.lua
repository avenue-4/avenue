-- scenarios/golden/wind_turbine.lua: a wind power plant (Up2x1_WindPower, lot IID 0x8a32e4cb) on
-- a new small Timbuktu city, in the original and in the port (tools/sc4golden.py). The turbine is
-- an animated S3D model (cSC4ModelMaker::AddModel's animated branch, model classes 0xaa123bf9 /
-- 0xea123be1 -> GetAnimatedModelFromResourceKey 0x1001a6fb7); the base is a plain model. Paused
-- after the placement, so only the blades move. Shots:
--   wind_z<k>   the camera on the lot at zoom k (5 the closest, then 4 and 3)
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
  case("golden.wind_turbine", function()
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
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("SetViewTarget", "cell", 32, 32)
    frames(60)
    value("shot_wind_z5", port("shot", "wind_z5"))
    for k = 4, 3, -1 do
      call("ZoomOut")
      call("SetViewTarget", "cell", 32, 32)
      frames(30)
      value("shot_wind_z" .. k, port("shot", "wind_z" .. k))
    end
    leave_city()
  end)
end)
