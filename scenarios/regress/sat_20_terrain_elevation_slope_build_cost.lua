-- scenarios/regress/sat_20_terrain_elevation_slope_build_cost.lua: the mayor's terrain brushes move the ground, and the
-- network tools refuse the ground that has become (or always was) too steep for them.
--   raise_stroke_ladder: three raise strokes over the same 5 x 5 box of the ground: the altitude at its centre climbs
--     with every stroke, the ground west of the box does not move, and each stroke charges the mayor something;
--   lower_stroke_ladder: two lower strokes over another box: the altitude of two cells in it falls with every stroke
--     and the ground east of the box does not move;
--   hill_tunnels_roads: a road across level ground is laid in full (21 cells) and so is one along the line
--     of the future hill (23 cells); after six raise strokes (the hill stands more than 50 metres over the ground beside
--     it) the road across it and the one along the other axis are both accepted with fewer cells on the surface than
--     on level ground (each goes under the hill);
--   natural_slopes_refuse_dirt_and_ground_highway: on the untouched map a road, a street, a one-way road, a rail line,
--     an avenue and a highway across the whole width are accepted (60 cells each, funds taken 0), the dirt road down the
--     steep column x = 45 and the ground highway down x = 55 are refused (status 2, 2 and 1 cells left), and the same
--     ground highway on the level part (z = 52..60) is accepted with 9 cells.
-- Behaviour: a raise stroke lifts the ground under the brush and a lower stroke sinks it, each stroke by a fixed step
--   and without touching ground outside the brush; a road is tunnelled under a hill it crosses (fewer surface cells, same
--   status); a dirt road or a ground highway is refused
--   on the steep natural ground and accepted on the level part; the network command
--   charges nothing in a paused scenario.
-- Why: the refusals and counts of natural_slopes (both its cities) are the original game's own (evidence/original-snapshots/
--   hunt_hard_network_slope_cost.roads.txt: road 0 / 60 cells at 0 funds, dirt road 2 / 2 cells; .heavy.txt: highway 0 /
--   60 cells, ground highway 55,2-55,40 2 / 1 cell), each recorded twice with identical values. The original has no
--   recording of the brush strokes, and its network cost is 0 in every drag of those files, so the altitudes (the
--   test kernel's own read of the terrain map) and the roads over the raised hill are checked as orderings only: the
--   port's own numbers are not the reference. What a slope costs in funds
--   cannot be checked: the paused scenario charges 0 for every drag, flat or not, in the original as in the port.
-- Port only (the brushes and the altitude are the test kernel's UI input).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_20
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("ui")
use("ui_routes")
use("terrain")

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }

-- One straight drag with its answer: status, network occupants of its box and funds taken.
local function drag(kind, x1, z1, x2, z2)
  local f0 = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local f1 = play_funds()
  local n = count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
  value("drag." .. kind .. "." .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2, tostring(st) .. " " .. tostring(n))
  return st, n, (f0 ~= nil and f1 ~= nil) and (f0 - f1) or nil
end

-- A rich founded small city, paused, as the brush cases of diff/rosetta_terrain_stroke_costs.lua start.
local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  port("deposit", 2000000)
  return true
end

local function can_terraform()
  if not port_has("click_item") or not port_has("altitude") then
    skip("no UI input (sc4test.click_item/altitude)")
    return false
  end
  return true
end

-- The altitude of a cell in hundredths of a metre (an integer).
local function cm(x, z)
  local a = port("altitude", x, z)
  if type(a) ~= "number" then
    fail_at(2, "no altitude at " .. x .. "," .. z)
    return 0
  end
  return math.floor(a * 100 + 0.5)
end

-- One brush stroke over a box; the funds it took.
local function stroke(menu, x1, z1, x2, z2)
  local f0 = play_funds()
  TERR.mayor_brush(menu, x1, z1, x2, z2, 12)
  return f0 - play_funds()
end

main(function()
  case("regress.sat_20_terrain_elevation_slope_build_cost.raise_stroke_ladder", function()
    if not can_terraform() or not fresh() then return end
    local west0 = cm(36, 42)
    local centre = { cm(46, 42) }
    local k = 1
    while k <= 3 do
      local cost = stroke("raise", 44, 40, 48, 44)
      centre[k + 1] = cm(46, 42)
      expect(cost > 0, "raise stroke " .. k .. " charged " .. tostring(cost))
      expect(centre[k + 1] > centre[k], "raise stroke " .. k .. " did not lift the centre: " .. centre[k] .. " -> " .. centre[k + 1])
      k = k + 1
    end
    expect_eq(cm(36, 42), west0, "altitude west of the brush after three strokes")
    leave_city()
  end)

  case("regress.sat_20_terrain_elevation_slope_build_cost.lower_stroke_ladder", function()
    if not can_terraform() or not fresh() then return end
    local east0 = cm(56, 52)
    local a, b = { cm(42, 52) }, { cm(44, 52) }
    local k = 1
    while k <= 2 do
      local cost = stroke("lower", 40, 50, 46, 54)
      a[k + 1], b[k + 1] = cm(42, 52), cm(44, 52)
      expect(cost > 0, "lower stroke " .. k .. " charged " .. tostring(cost))
      expect(a[k + 1] < a[k], "lower stroke " .. k .. " did not sink 42,52: " .. a[k] .. " -> " .. a[k + 1])
      expect(b[k + 1] < b[k], "lower stroke " .. k .. " did not sink 44,52: " .. b[k] .. " -> " .. b[k + 1])
      k = k + 1
    end
    expect_eq(cm(56, 52), east0, "altitude east of the brush after two strokes")
    leave_city()
  end)

  case("regress.sat_20_terrain_elevation_slope_build_cost.hill_tunnels_roads", function()
    if not can_terraform() then return end
    -- Level ground first: the two drags are laid in full.
    if not fresh() then return end
    local st, n = drag("Road", 36, 42, 56, 42)
    expect_eq(st, 0, "road across level ground: status")
    expect_eq(n, 21, "road across level ground: cells")
    leave_city()
    if not fresh() then return end
    st, n = drag("Road", 46, 30, 46, 52)
    expect_eq(st, 0, "road along the line of the future hill: status")
    expect_eq(n, 23, "road along the line of the future hill: cells")
    leave_city()

    -- The ground between raised into a hill: both roads are accepted and go under the hill, so fewer of their
    -- cells stand on the surface than on level ground.
    if not fresh() then return end
    local k = 1
    while k <= 6 do
      stroke("raise", 44, 40, 48, 44)
      k = k + 1
    end
    expect(cm(46, 42) - cm(36, 42) > 5000, "the hill is not 50 metres above the level ground beside it")
    st, n = drag("Road", 36, 42, 56, 42)
    expect_eq(st, 0, "road across the hill: status")
    expect(n > 0 and n < 21, "road across the hill: " .. tostring(n) .. " cells on the surface, not fewer than 21")
    leave_city()
    if not fresh() then return end
    k = 1
    while k <= 6 do
      stroke("raise", 44, 40, 48, 44)
      k = k + 1
    end
    st, n = drag("Road", 46, 30, 46, 52)
    expect_eq(st, 0, "road over the hill along the other axis: status")
    expect(n > 0 and n < 23, "road over the hill along the other axis: " .. tostring(n) .. " cells on the surface, not fewer than 23")
    leave_city()
  end)

  case("regress.sat_20_terrain_elevation_slope_build_cost.natural_slopes_refuse_dirt_and_ground_highway", function()
    -- The drags and their order are those of diff/hunt_hard_network_slope_cost.lua (the roads case).
    if not fresh() then return end
    local st, n, cost = drag("Road", 2, 30, 61, 30)
    expect_eq(st, 0, "road across the map: status")
    expect_eq(n, 60, "road across the map: cells")
    expect_eq(cost, 0, "road across the map: funds taken")
    st, n = drag("Street", 20, 2, 20, 61)
    expect_eq(st, 0, "street down the map: status")
    expect_eq(n, 60, "street down the map: cells")
    st, n = drag("OneWayRoad", 2, 45, 61, 45)
    expect_eq(st, 0, "one-way road across the map: status")
    expect_eq(n, 60, "one-way road across the map: cells")
    st, n, cost = drag("DirtRoad", 45, 2, 45, 61)
    expect_eq(st, 2, "dirt road down the steep column: status")
    expect_eq(n, 2, "dirt road down the steep column: cells left behind")
    expect_eq(cost, 0, "dirt road down the steep column: funds taken")
    leave_city()

    -- The heavy case of the same file: rail, avenue and highway cross the map, the ground highway is refused.
    if not fresh() then return end
    st, n = drag("Rail", 2, 20, 61, 20)
    expect_eq(st, 0, "rail across the map: status")
    expect_eq(n, 60, "rail across the map: cells")
    st, n = drag("Avenue", 30, 2, 30, 61)
    expect_eq(st, 0, "avenue down the map: status")
    expect_eq(n, 60, "avenue down the map: cells")
    st, n = drag("Highway", 2, 50, 61, 50)
    expect_eq(st, 0, "highway across the map: status")
    expect_eq(n, 60, "highway across the map: cells")
    st, n = drag("GroundHighway", 55, 2, 55, 40)
    expect_eq(st, 2, "ground highway down the steep column: status")
    expect_eq(n, 1, "ground highway down the steep column: cells left behind")
    leave_city()

    -- The same kind of ground highway on the level south-east is accepted.
    if not fresh() then return end
    st, n = drag("GroundHighway", 55, 52, 55, 60)
    expect_eq(st, 0, "ground highway on the level part: status")
    expect_eq(n, 9, "ground highway on the level part: cells")
    leave_city()
  end)
end)
