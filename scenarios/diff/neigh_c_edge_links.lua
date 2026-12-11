-- scenarios/diff/neigh_c_edge_links.lua: which network kinds reach the city edge, one geometry per case.
--   Every case is a single small city (a coal plant, a water tower, residential and industrial zones on a road)
--   toward an unfounded neighbour, with exactly ONE edge link laid on top: a power line, a water pipe, an
--   avenue, a monorail, an elevated (light) rail, a ground highway, two parallel roads onto the east edge, or
--   a road onto the north and the east edge at once. The city is then read for 2 months (snapshot m00..m02).
--   A raw drag is used for the links: the status and the occupants are values, a refusal is not a failure.
--   Only cross-binary commands are used (no port-only probe): everything below runs on the original too.
-- Run: tools/sc4diff.py scenarios/diff/neigh_c_edge_links.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "neigh_c_edge_links.avenue_edge", "neigh_c_edge_links.elevated_rail_edge", "neigh_c_edge_links.ground_highway_edge", "neigh_c_edge_links.monorail_edge", "neigh_c_edge_links.pipe_edge", "neigh_c_edge_links.power_edge", "neigh_c_edge_links.road_north_east", "neigh_c_edge_links.two_roads_east" })

-- A raw drag: status and occupants are values, a refusal is not a failure.
local function net(kind, x1, z1, x2, z2, tag)
  local t = kind
  if kind == "Monorail" then t = 9 end
  if kind == "GroundHighway" then t = 12 end
  local st = call("PlaceNetwork", t, x1, z1, x2, z2, false)
  frames(2)
  value("net." .. tag .. ".status", tostring(st))
  value("net." .. tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
end

-- A single city: coal plant, water tower, a road with residential and industrial zones; then `links`, then
-- the months read as m00 (the state at the start), m01 and m02.
local function single(tag, links)
  if not play_new_city("Timbuktu", "small") then return end
  call("SetCityName", "Edge_" .. tag)
  port("deposit", 1000000)
  step_lot("coal", 52, 20, 0, tag .. ".coal")
  step_net("PowerLine", 53, 24, 53, 36, tag .. ".pline")
  step_net("Pipe", 50, 26, 50, 31, tag .. ".pipe")
  step_lot("tower", 49, 24, 0, tag .. ".tower")
  step_net("Road", 30, 32, 52, 32, tag .. ".road")
  step_zone(1, 30, 33, 52, 38, tag .. ".res")
  step_zone(8, 30, 26, 52, 31, tag .. ".ind")
  if links then links() end
  snapshot("m00")
  local m = 1
  while m <= 2 do
    advance_month()
    snapshot("m0" .. m)
    m = m + 1
  end
  leave_city()
end

main(function()
  case("neigh_c_edge_links.power_edge", function()
    single("power", function()
      step_net("PowerLine", 54, 36, 63, 36, "power.edge")
    end)
  end)
  case("neigh_c_edge_links.pipe_edge", function()
    single("pipe", function()
      step_net("Pipe", 51, 28, 63, 28, "pipe.edge")
    end)
  end)
  case("neigh_c_edge_links.avenue_edge", function()
    single("avenue", function()
      net("Avenue", 30, 46, 63, 46, "avenue")
    end)
  end)
  case("neigh_c_edge_links.monorail_edge", function()
    single("mono", function()
      net("Monorail", 30, 42, 63, 42, "mono")
    end)
  end)
  case("neigh_c_edge_links.elevated_rail_edge", function()
    -- LightRail is the elevated-rail network kind the PlaceNetwork command names (type 8).
    single("elev", function()
      net("LightRail", 30, 42, 63, 42, "elev")
    end)
  end)
  case("neigh_c_edge_links.ground_highway_edge", function()
    single("ghwy", function()
      net("GroundHighway", 20, 45, 63, 45, "ghwy")
    end)
  end)
  case("neigh_c_edge_links.two_roads_east", function()
    single("two", function()
      step_net("Road", 53, 32, 63, 32, "two.road_a")
      step_net("Road", 30, 40, 63, 40, "two.road_b")
    end)
  end)
  case("neigh_c_edge_links.road_north_east", function()
    single("ne", function()
      step_net("Road", 53, 32, 63, 32, "ne.east")
      step_net("Road", 40, 0, 40, 31, "ne.north")
    end)
  end)
end)
