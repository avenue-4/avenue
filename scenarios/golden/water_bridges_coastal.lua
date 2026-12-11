-- scenarios/golden/water_bridges_coastal.lua: the river of the shipped London/Fulham city, in the
-- original and in the port (tools/sc4golden.py): water surface, beaches and shore textures, then a
-- road dragged across the river. The camera goes to the river by cell (SetViewTarget). Paused.
-- The bridge is recorded, not required: the game may refuse the drag (status 2), and both sides
-- must then answer the same. Shots:
--   coast-z4    the river bank at the second closest zoom
--   coast-z5    the same bank at the closest zoom
--   coast-rot1  second closest zoom after one RotateCW
--   bridge      the road across the river, rotation back to the first one
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")

-- Fulham is 128 x 128; at row 96 the river covers about cells 48..55.
local SHORE_X, SHORE_Z = 48, 96
local ROAD_X1, ROAD_X2, ROAD_Z = 36, 72, 100

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function look(x, z)
  call("SetViewTarget", "cell", x, z)
  frames(5)
end

main(function()
  case("golden.water_bridges_coastal", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Fulham", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    sc4test.mouse(1000, 20)
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    look(SHORE_X, SHORE_Z)
    shot("coast-z4")
    call("ZoomIn")
    look(SHORE_X, SHORE_Z)
    shot("coast-z5")
    call("ZoomOut")
    call("RotateCW")
    look(SHORE_X, SHORE_Z)
    shot("coast-rot1")
    call("RotateCCW")
    frames(5)

    port("deposit", 2000000)
    local st = call("PlaceNetwork", "Road", ROAD_X1, ROAD_Z, ROAD_X2, ROAD_Z, false)
    frames(5)
    value("bridge.status", tostring(st))
    value("bridge.occupants", count("Network", ROAD_X1, ROAD_Z, ROAD_X2, ROAD_Z) or "nil")
    look(math.floor((ROAD_X1 + ROAD_X2) / 2), ROAD_Z)
    shot("bridge")
    leave_city()
  end)
end)
