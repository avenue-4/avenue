-- scenarios/golden/day_night_lights.lua: the shipped London/Kensington city in day-only and then
-- night-only lighting (cSC4View3DWin EnableDayOnly / EnableNightOnly), paused, so the lit windows
-- and street lights show in the second picture. Shots:
--   day    the city in daylight
--   night  the same camera at night
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("golden.day_night_lights", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    must("EnableDayOnly")
    frames(30)
    value("shot_day", port("shot", "day"))
    frames(2)
    must("EnableNightOnly")
    frames(30)
    value("shot_night", port("shot", "night"))
    frames(2)
    call("EnableDayAndNight")
    frames(2)
    leave_city()
  end)
end)
