-- scenarios/golden/nam_real_pixel.lua: a 2x2 road loop with four road legs, an avenue and a rail
-- line in a new small Timbuktu tile, in the original and in the port (tools/sc4golden.py). With
-- the Network Addon Mod's .dat content in the Plugins folder (SC4_TEST_PLUGINS_DIR on the port,
-- the copied Plugins of the oracle run) the 2x2 loop becomes the NAM roundabout and the roads,
-- avenue and rail use the NAM textures and props; without it the same drags give the vanilla
-- loop and the scenario still passes. Paused. Shots:
--   nam-roundabout-z4  second closest zoom on the loop and its legs
--   nam-roundabout-z5  closest zoom on the loop
--   nam-rotated        nam-roundabout-z4 after one RotateCW, with the avenue
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local CX, CZ = 30, 30   -- north-west cell of the 2x2 loop

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function look(x, z)
  call("SetViewTarget", "cell", x, z)
  frames(5)
end

-- A drag the game may refuse (a loop segment can be merged by the previous one): only its status
-- is recorded.
local function try_net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", kind, x1, z1, x2, z2, false)
  frames(2)
  value(tag, tostring(st))
end

main(function()
  case("golden.nam_real_pixel", function()
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 5000000)
    sc4test.mouse(1000, 20)

    -- The 2x2 loop: four one-cell-wide drags around the square.
    try_net("Road", CX, CZ, CX + 1, CZ, "loop.n")
    try_net("Road", CX + 1, CZ, CX + 1, CZ + 1, "loop.e")
    try_net("Road", CX + 1, CZ + 1, CX, CZ + 1, "loop.s")
    try_net("Road", CX, CZ + 1, CX, CZ, "loop.w")
    -- Legs out of the loop.
    step_net("Road", CX - 12, CZ, CX - 1, CZ, "leg.w")
    step_net("Road", CX + 2, CZ + 1, CX + 13, CZ + 1, "leg.e")
    step_net("Road", CX + 1, CZ - 12, CX + 1, CZ - 1, "leg.n")
    step_net("Road", CX, CZ + 2, CX, CZ + 13, "leg.s")
    -- An avenue and a rail line nearby.
    step_net("Avenue", CX - 14, CZ + 8, CX - 14, CZ + 30, "avenue")
    step_net("Rail", CX + 16, CZ - 10, CX + 16, CZ + 20, "rail")
    frames(10)

    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    look(CX + 1, CZ + 1)
    call("EnableDayOnly")
    frames(10)
    shot("nam-roundabout-z4")

    call("ZoomIn")
    look(CX + 1, CZ + 1)
    shot("nam-roundabout-z5")
    call("ZoomOut")

    call("RotateCW")
    look(CX - 4, CZ + 6)
    shot("nam-rotated")
    call("RotateCCW")
    call("EnableDayAndNight")
    frames(2)
    leave_city()
  end)
end)
