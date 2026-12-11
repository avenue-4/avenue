-- scenarios/golden/kensington_view.lua: the first golden-image and PCM scenario (tools/sc4golden.py
-- runs it in the original and in the port and compares the pictures and the sound). The shipped
-- founded city London/Kensington (terrain, zones, buildings, roads) with the camera it was saved
-- with, paused as soon as it is open so nothing moves between the two runs; one shot after the
-- settle frames, then `sound` more frames for the PCM tap (the city's ambience). Arguments: those
-- of the prelude, plus sound:<frames> (default 90).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("golden.kensington_view", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    value("shot", port("shot", "city"))
    frames(2)
    frames(argnum("sound", 90))
    value("shot2", port("shot", "city_later"))
    frames(2)
    leave_city()
  end)
end)
