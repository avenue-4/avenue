-- scenarios/regress/sat_14_highways_bridges_ferry_connectivity.lua: highways, ground highways and avenues laid across
-- Timbuktu's terrain, where they join, where they are refused, and the ferry lots that need a shore.
--   highway_cells_and_ground_highway_cells: a long and a short highway, then the same two as ground highways in
--     another city: each drag is one occupant per cell of its line (55 and 11), and the network count of the dump is
--     the highway count (132) of the one kind and 0 of the other;
--   highway_crosses_road_and_highway: a road with a highway across it (the two share the crossing and keep their own
--     counts), and two highways crossing each other;
--   highway_end_on_road_is_refused: a highway starting where a road ends is refused and leaves nothing behind;
--   highway_demolish_takes_exactly_its_cells: a highway with its middle demolished: the demolish answers the cost of the
--     cells, charges nothing, leaves no occupant in the box and takes exactly the cells from the count;
--   avenue_sweep_cells: five rows and three columns of avenue across the whole map: all eight drags are accepted with 60
--     occupants each, and the network count is the avenue count (900);
--   highway_sweep_terrain_refusals: the same eight drags as highways: the five rows are accepted, the three columns are
--     refused (the ground drops away where a highway cannot bridge it) and leave only the cells where they cross the
--     rows;
--   ferry_lots_are_refused_inland: the passenger ferry and the ferry terminal on dry land, in all four facings: every
--     placement is refused and no building appears.
-- Behaviour: PlaceNetwork lays one network cell per tile of a straight line and counts it in the type of the line;
--   lines of different types sharing a tile keep their own counts; a line that the terrain does not allow (a highway
--   over steep ground, a highway ending on the end of a road) is refused with status 2; the network command charges
--   nothing in a paused scenario and Demolish answers a cost without charging it; a lot that needs the shore is
--   refused anywhere inland.
-- Why: every layout and every number is a value of the original game's recordings (evidence/original-snapshots/
--   net_highway_a.highway_cost.txt, .ground_cost.txt, .cross_road.txt, .highway_over_highway.txt, .ramp_on_road.txt,
--   .bulldoze_refund.txt; net_bridge_tunnel.avenue.txt, .highway.txt; seaport_b.ferry_inland_refusal.txt), each recorded
--   twice with identical values.
-- Port only (the dump's network counts are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_14
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- One straight drag with its answer: status, funds taken, and the network occupants of its box.
local function drag(kind, x1, z1, x2, z2)
  local f0 = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local f1 = play_funds()
  local n = count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
  value("drag." .. kind .. "." .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2, tostring(st) .. " " .. tostring(n))
  return st, n, (f0 ~= nil and f1 ~= nil) and (f0 - f1) or nil
end

-- A drag that must be accepted, with `cells` occupants and no charge.
local function laid(kind, x1, z1, x2, z2, cells, what)
  local st, n, cost = drag(kind, x1, z1, x2, z2)
  expect_eq(st, 0, what .. ": status")
  expect_eq(n, cells, what .. ": network occupants")
  expect_eq(cost, 0, what .. ": funds taken")
end

-- A new small city in the playing state of the recordings.
local function start()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  return true
end

-- The dump's network counts, by network type.
local function nets(tag)
  return snapshot(tag)
end

main(function()
  case("regress.sat_14_highways_bridges_ferry_connectivity.highway_cells_and_ground_highway_cells", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    if not start() then return end
    local funds0 = play_funds()
    laid("Highway", 4, 10, 58, 10, 55, "long highway")
    laid("Highway", 4, 40, 14, 40, 11, "short highway")
    local s = nets("highway")
    expect_eq(snapnum(s, "net2"), 132, "highway cells of the dump")
    expect_eq(snapnum(s, "net12"), 0, "ground highway cells in a highway city")
    expect_eq(play_funds(), funds0, "funds after the highways")
    leave_city()

    if not start() then return end
    funds0 = play_funds()
    laid("GroundHighway", 4, 10, 58, 10, 55, "long ground highway")
    laid("GroundHighway", 4, 40, 14, 40, 11, "short ground highway")
    s = nets("ground")
    expect_eq(snapnum(s, "net12"), 132, "ground highway cells of the dump")
    expect_eq(snapnum(s, "net2"), 0, "highway cells in a ground highway city")
    expect_eq(play_funds(), funds0, "funds after the ground highways")
    leave_city()
  end)

  case("regress.sat_14_highways_bridges_ferry_connectivity.highway_crosses_road_and_highway", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    if not start() then return end
    laid("Road", 30, 4, 30, 58, 55, "road")
    laid("Highway", 4, 30, 58, 30, 55, "highway across the road")
    local s = nets("road_and_highway")
    expect_eq(snapnum(s, "net0"), 55, "road cells with a highway across them")
    expect_eq(snapnum(s, "net2"), 110, "highway cells with a road across them")
    leave_city()

    if not start() then return end
    laid("Highway", 4, 30, 58, 30, 55, "east-west highway")
    laid("Highway", 30, 4, 30, 58, 55, "north-south highway")
    s = nets("two_highways")
    expect_eq(snapnum(s, "net2"), 216, "highway cells of two crossing highways")
    expect_eq(snapnum(s, "net0"), 0, "road cells in a city of highways")
    leave_city()
  end)

  case("regress.sat_14_highways_bridges_ferry_connectivity.highway_end_on_road_is_refused", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    if not start() then return end
    local funds0 = play_funds()
    laid("Road", 20, 20, 20, 40, 21, "road")
    local st, n, cost = drag("Highway", 20, 41, 50, 41)
    expect_eq(st, 2, "status of a highway starting on the end of a road")
    expect_eq(n, 0, "network occupants left by the refused highway")
    expect_eq(cost, 0, "funds taken by the refused highway")
    local s = nets("refused")
    expect_eq(snapnum(s, "net0"), 21, "road cells after the refusal")
    expect_eq(snapnum(s, "net2"), 0, "highway cells after the refusal")
    expect_eq(play_funds(), funds0, "funds after the refusal")
    leave_city()
  end)

  case("regress.sat_14_highways_bridges_ferry_connectivity.highway_demolish_takes_exactly_its_cells", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    if not start() then return end
    laid("Highway", 4, 20, 40, 20, 37, "highway")
    local s1 = nets("built")
    expect_eq(snapnum(s1, "net2"), 74, "highway cells before the demolition")
    local st, cost = uncharged("Demolish", 15, 20, 25, 20, "None")
    expect_eq(st, 0, "Demolish of the middle of the highway")
    expect_eq(cost, 1100, "the cost Demolish answers for the middle of the highway")
    frames(3)
    expect_eq(count({ "Network" }, 15, 20, 25, 20), 0, "network occupants left in the demolished box")
    local s2 = nets("after")
    expect_eq(snapnum(s2, "net2"), 52, "highway cells after the demolition")
    expect_eq(count({ "Network" }, 4, 20, 14, 20), 11, "network occupants of the highway's west piece")
    leave_city()
  end)

  -- Five full-width rows and three full-length columns of one kind, as diff/net_bridge_tunnel.lua lays them.
  local ROWS = { 6, 18, 30, 42, 56 }
  local COLS = { 10, 32, 54 }
  local function sweep(kind, col_status, col_cells)
    if not start() then return nil end
    port("deposit", 5000000)
    local funds0 = play_funds()
    local i = 1
    while ROWS[i] do
      local st, n, cost = drag(kind, 2, ROWS[i], 61, ROWS[i])
      expect_eq(st, 0, kind .. " row " .. ROWS[i] .. ": status")
      expect_eq(n, 60, kind .. " row " .. ROWS[i] .. ": network occupants")
      expect_eq(cost, 0, kind .. " row " .. ROWS[i] .. ": funds taken")
      i = i + 1
    end
    i = 1
    while COLS[i] do
      local st, n, cost = drag(kind, COLS[i], 2, COLS[i], 61)
      expect_eq(st, col_status, kind .. " column " .. COLS[i] .. ": status")
      expect_eq(n, col_cells, kind .. " column " .. COLS[i] .. ": network occupants")
      expect_eq(cost, 0, kind .. " column " .. COLS[i] .. ": funds taken")
      i = i + 1
    end
    local s = nets(kind .. "_built")
    expect_eq(play_funds(), funds0, "funds after the " .. kind .. " sweep")
    return s
  end

  case("regress.sat_14_highways_bridges_ferry_connectivity.avenue_sweep_cells", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    local s = sweep("Avenue", 0, 60)
    if not s then return end
    expect_eq(snapnum(s, "net6"), 900, "avenue cells of the dump")
    expect_eq(snapnum(s, "net0") + snapnum(s, "net2") + snapnum(s, "net12"), 0, "road, highway or ground highway cells in an avenue city")
    leave_city()
  end)

  case("regress.sat_14_highways_bridges_ferry_connectivity.highway_sweep_terrain_refusals", function()
    if not port_has("dump") then return skip("port only: the network counts are read from the state dump") end
    local s = sweep("Highway", 2, 10)
    if not s then return end
    expect_eq(snapnum(s, "net2"), 600, "highway cells of the dump")
    expect_eq(snapnum(s, "net6"), 0, "avenue cells in a highway city")
    leave_city()
  end)

  case("regress.sat_14_highways_bridges_ferry_connectivity.ferry_lots_are_refused_inland", function()
    if not start() then return end
    local passenger = lot_named("Utils1x2_passengerferry")
    local terminal = lot_named("Utils3x3_ferry_terminal")
    if not expect(passenger ~= nil and terminal ~= nil, "the ferry lots are missing from the catalog") then return end
    local before = count("Building")
    local f = 0
    while f <= 3 do
      local lots = { { passenger, 28, 28, "passenger" }, { terminal, 28, 40, "terminal" } }
      local i = 1
      while lots[i] do
        local lot, x, z, tag = lots[i][1], lots[i][2], lots[i][3], lots[i][4]
        local w, d = lot.w, lot.d
        if f == 1 or f == 3 then w, d = d, w end
        local f0 = play_funds()
        local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), f, false, false)
        frames(2)
        value("ferry." .. tag .. ".f" .. f, tostring(st))
        expect_eq(st, 2, "PlaceLot of the " .. tag .. " ferry lot inland, facing " .. f)
        expect_eq(count("Building", x, z, x + w - 1, z + d - 1), 0, "buildings on the refused " .. tag .. " ferry lot, facing " .. f)
        expect_eq(play_funds(), f0, "funds taken by the refused " .. tag .. " ferry lot, facing " .. f)
        i = i + 1
      end
      f = f + 1
    end
    expect_eq(count("Building"), before, "buildings of the city after the refusals")
    leave_city()
  end)
end)
