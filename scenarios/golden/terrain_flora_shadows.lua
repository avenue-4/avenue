-- scenarios/golden/terrain_flora_shadows.lua: the hills of the shipped Timbuktu "Making Money
-- Tutorial" city, in the original and in the port (tools/sc4golden.py): slope lighting and terrain
-- texture blending, trees, and the shadows of trees and buildings across two rotations and three
-- zooms. The camera sits where the ridge falls to the flat ground. Paused. Shots:
--   terrain-r0  second closest zoom, the saved rotation
--   terrain-r1  the same after one RotateCW
--   terrain-z5  closest zoom, the saved rotation
--   terrain-z3  third closest zoom, the saved rotation
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")

-- A 128 x 128 city whose ridge runs down the west half.
local CX, CZ = 64, 80

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function look()
  call("SetViewTarget", "cell", CX, CZ)
  frames(5)
end

main(function()
  case("golden.terrain_flora_shadows", function()
    if not open_region("Timbuktu") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Making Money Tutorial", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    sc4test.mouse(1000, 20)
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    look()
    shot("terrain-r0")
    call("RotateCW")
    look()
    shot("terrain-r1")
    call("RotateCCW")
    call("ZoomIn")
    look()
    shot("terrain-z5")
    call("ZoomOut")
    call("ZoomOut")
    look()
    shot("terrain-z3")
    leave_city()
  end)
end)
