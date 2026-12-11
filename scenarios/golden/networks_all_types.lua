-- scenarios/golden/networks_all_types.lua: parallel strips of street, road, one-way road, avenue,
-- rail, ground highway and elevated highway with two cross streets, a road toll booth and a
-- passenger rail station, in a new small Timbuktu tile, in the original and in the port
-- (tools/sc4golden.py): network textures, intersections and crossings. The strips must be placed;
-- the crossings, the toll booth and the station are recorded, and both sides must answer the same.
-- Paused. Shots:
--   nets-z4    the middle of the strips at the second closest zoom
--   nets-z5    the road and one-way crossings at the closest zoom
--   nets-rot1  nets-z4 after one RotateCW
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function look(x, z)
  call("SetViewTarget", "cell", x, z)
  frames(5)
end

-- A drag the game may refuse: only its status is recorded.
local function try_net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", kind, x1, z1, x2, z2, false)
  frames(2)
  value(tag, tostring(st))
end

local function try_lot(pattern, x, z, tag)
  local lot = lot_named(pattern)
  if not expect(lot ~= nil, "no catalog lot " .. pattern) then return end
  local st = call("PlaceLot", lot.id, x, z, 0, false, false)
  frames(2)
  value(tag, tostring(st))
end

main(function()
  case("golden.networks_all_types", function()
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    step_net("Street", 12, 12, 52, 12, "street")
    step_net("Road", 12, 17, 52, 17, "road")
    step_net("OneWayRoad", 12, 22, 52, 22, "oneway")
    step_net("Avenue", 12, 27, 52, 27, "avenue")
    step_net("Rail", 12, 33, 52, 33, "rail")
    step_net("GroundHighway", 12, 40, 52, 40, "ground_highway")
    step_net("Highway", 12, 47, 52, 47, "highway")
    -- Road across the surface strips, street across them and the rail.
    try_net("Road", 22, 9, 22, 30, "cross_road")
    try_net("Street", 40, 9, 40, 36, "cross_street")
    try_lot("Utils1x1_TollBooth_road", 31, 17, "toll")
    -- The 2x2 station right south of the rail (PlaceLot takes the cell of its centre).
    try_lot(PLAY.LOTS.rail_station, 31, 35, "station")

    sc4test.mouse(1000, 20)
    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    look(30, 28)
    shot("nets-z4")
    call("ZoomIn")
    look(22, 20)
    shot("nets-z5")
    call("ZoomOut")
    call("RotateCW")
    look(30, 28)
    shot("nets-rot1")
    leave_city()
  end)
end)
