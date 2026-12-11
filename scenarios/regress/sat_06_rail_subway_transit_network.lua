-- scenarios/regress/sat_06_rail_subway_transit_network.lua: rail, subway, light rail and monorail lines with their
-- stations laid on a small town; the network cells and the station buildings must be exactly what was built.
--   rail_line_station_and_bulldoze: a rail line along z = 56 (19 cells), a road link to it (6 cells) and a passenger
--     station; then the rail demolished;
--   rail_crosses_the_town_road: a rail line across the town's road (26 cells, the crossing shares a cell);
--   subway_line_and_stations: a subway line under z = 47 (17 cells) with a station at each end;
--   light_rail_and_monorail: a light-rail line and a monorail line (17 cells each) with a station at both ends,
--     each in its own city;
--   grand_station_on_rail: a rail line with a grand station beside it.
-- Behaviour: a straight PlaceNetwork leaves one network cell per tile of the line, counted by the network type of the
--   state dump (0 road, 1 rail, 4 pipe, 7 subway, 8 light rail, 9 monorail); a station lot adds its own track cells
--   to the line it serves (a light-rail or monorail station 3 cells each, a grand rail station 10) and is one
--   building; two lines of different kinds sharing a tile keep their own counts; demolishing a line takes exactly its
--   cells and leaves the other lines alone.
-- Why: the town, the order of the steps and the box counts are those of diff/net_rail_mono_a.lua, whose counts the
--   original game produced twice (evidence/original-snapshots/net_rail_mono_a.*.txt: net1 19, net7 17, net8 23, net9 23,
--   net1 26 with the crossing, net1 29 with the grand station, 2 station buildings on a line, 1 on a rail); cell
--   counts and lot counts do not depend on how far the simulation has run, so they are checked before any month.
-- Port only (the state dump's network counts are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_06
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The base town of diff/net_rail_mono_a.lua: coal plant, a road south from z = 16 at x = 11 with a branch along z = 48,
-- R and I zones, a water tower with its pipe.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 12, 48, 30, 48, "branch")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- A straight PlaceNetwork whose answer is checked: status 0 and `want` network occupants in its box.
local function net(kind, x1, z1, x2, z2, want, tag)
  local st = call("PlaceNetwork", kind == "Monorail" and 9 or kind, x1, z1, x2, z2, false)
  frames(2)
  expect_eq(st, 0, "PlaceNetwork " .. tag)
  local n = count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
  value(tag .. ".occupants", n)
  expect_eq(n, want, "network occupants of " .. tag)
end

-- Buildings on the transit sites (the box of diff/net_rail_mono_a.lua).
local function transit()
  return count("Building", 5, 40, 30, 62)
end

-- The network counts of the town's snapshot: net0 road, net1 rail, net4 pipe, net7 subway, net8 light rail, net9 monorail.
local function nets(tag)
  local s = snapshot(tag)
  return s
end

-- The counts that must not change when a transit line goes in: the town's own road and pipe.
local function expect_town_nets(s, roads, what)
  expect_eq(snapnum(s, "net0"), roads, what .. ": road cells")
  expect_eq(snapnum(s, "net4"), 30, what .. ": pipe cells")
end

main(function()
  case("regress.sat_06_rail_subway_transit_network.rail_line_station_and_bulldoze", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    local s0 = nets("town")
    expect_town_nets(s0, 54, "the town")
    expect_eq(snapnum(s0, "net1"), 0, "rail cells before the line")
    expect_eq(transit(), 0, "transit buildings before the line")
    net("Rail", 12, 56, 30, 56, 19, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    expect_eq(count({ "Network" }, 11, 51, 11, 56), 6, "network occupants of the road link")
    step_lot("rail_station", 16, 53, 0, "station")
    local s1 = nets("m0")
    expect_eq(snapnum(s1, "net1"), 19, "rail cells of the line")
    expect_town_nets(s1, 60, "the town with the link road")
    expect_eq(transit(), 1, "transit buildings: the station")
    expect_eq(snapnum(s1, "net7") + snapnum(s1, "net8") + snapnum(s1, "net9"), 0, "other transit lines appeared")

    -- Demolishing the line takes the rail and nothing else.
    expect_eq(call("Demolish", 12, 56, 30, 56, "None"), 0, "Demolish of the rail line")
    frames(3)
    expect_eq(count({ "Network" }, 12, 56, 30, 56), 0, "network occupants left on the demolished line")
    local s2 = nets("demolished")
    expect_eq(snapnum(s2, "net1"), 0, "rail cells after the demolition")
    expect_town_nets(s2, 60, "the town after the demolition")
    expect_eq(transit(), 1, "the station after the rail was demolished")
    leave_city()
  end)

  case("regress.sat_06_rail_subway_transit_network.rail_crosses_the_town_road", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    net("Rail", 5, 45, 30, 45, 26, "rail.cross")
    local s = nets("m0")
    expect_eq(snapnum(s, "net1"), 26, "rail cells of the crossing line")
    expect_eq(snapnum(s, "net0"), 54, "road cells: the crossing tile stays a road tile")
    expect_eq(snapnum(s, "net4"), 30, "pipe cells")
    expect_eq(transit(), 0, "transit buildings with no station")
    leave_city()
  end)

  case("regress.sat_06_rail_subway_transit_network.subway_line_and_stations", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    step_net("Subway", 12, 47, 28, 47, "subway")
    local s1 = nets("line")
    expect_eq(snapnum(s1, "net7"), 17, "subway cells of the line")
    expect_eq(transit(), 0, "transit buildings with the line and no station")
    step_lot("subway_station", 12, 47, 0, "st1")
    step_lot("subway_station", 28, 47, 0, "st2")
    local s2 = nets("m0")
    expect_eq(snapnum(s2, "net7"), 17, "subway cells with both stations")
    expect_town_nets(s2, 54, "the town above the subway")
    expect_eq(transit(), 2, "transit buildings: the two stations")
    expect_eq(snapnum(s2, "net1") + snapnum(s2, "net8") + snapnum(s2, "net9"), 0, "surface lines appeared")
    leave_city()
  end)

  case("regress.sat_06_rail_subway_transit_network.light_rail_line_and_stations", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    net("LightRail", 12, 47, 28, 47, 17, "lr")
    step_lot("LightRailStation", 14, 46, 0, "lr1")
    step_lot("LightRailStation", 24, 46, 0, "lr2")
    local s = nets("m0")
    expect_eq(snapnum(s, "net8"), 23, "light-rail cells: 17 of line and 3 under each station")
    expect_town_nets(s, 54, "the town beside the light rail")
    expect_eq(transit(), 2, "transit buildings: the two stations")
    expect_eq(snapnum(s, "net9"), 0, "monorail cells in a light-rail city")
    leave_city()
  end)

  case("regress.sat_06_rail_subway_transit_network.monorail_line_and_stations", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    net("Monorail", 12, 47, 28, 47, 17, "mono")
    step_lot("MonorailStation", 14, 46, 0, "mono1")
    step_lot("MonorailStation", 24, 46, 0, "mono2")
    local s = nets("m0")
    expect_eq(snapnum(s, "net9"), 23, "monorail cells: 17 of line and 3 under each station")
    expect_town_nets(s, 54, "the town beside the monorail")
    expect_eq(transit(), 2, "transit buildings: the two stations")
    expect_eq(snapnum(s, "net8"), 0, "light-rail cells in a monorail city")
    leave_city()
  end)

  case("regress.sat_06_rail_subway_transit_network.grand_station_on_rail", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not town() then return end
    net("Rail", 12, 56, 30, 56, 19, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_lot("GrandRailStation", 16, 57, 0, "grand")
    local s = nets("m0")
    expect_eq(snapnum(s, "net1"), 29, "rail cells: 19 of line and 10 of the grand station")
    expect_town_nets(s, 60, "the town with the link road")
    expect_eq(transit(), 1, "transit buildings: the grand station")
    leave_city()
  end)
end)
