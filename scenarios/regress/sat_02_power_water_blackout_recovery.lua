-- scenarios/regress/sat_02_power_water_blackout_recovery.lua: a town loses its power and its water, then gets them back.
--   plant_and_tower_cut_recovery: the grown town of diff/e2e_utility_cut.lua (coal plant, road, residential and
--     industrial zones, a pipe and a water tower); the plant and the tower are bulldozed and a month runs in
--     blackout and drought, both are built again and two more months run;
--   power_line_cut_isolates: a power line from the plant to a block of homes loses an eight-cell span in the middle,
--     the line and the homes beyond the cut go dark, and laying the span again lights them.
-- Behaviour: a building is powered only while a plant is wired to it, and watered only while a tower serves it; the
--   power and water simulators recount at every month end, so the counts in a month's snapshot follow what was
--   built before the month closed.
-- Why: the growth steps and the whole cut month are those of diff/e2e_utility_cut.lua, whose counts the original game
--   produced twice (evidence/original-snapshots/diff.e2e_utility_cut.txt: 56 powered and 0 unpowered, 18 watered and
--   38 unwatered after four months; 0 powered, 55 unpowered, 0 watered and 55 unwatered once the plant and the
--   tower are gone); the recovery only has to bring back what the cut took away.
-- Port only (the dump and the per-cell power probe are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_02
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local COAL = tonumber("02000002", 16)

-- A snapshot and the box counts of the town (the dump's power and water counts, buildings per zone).
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  return s
end

-- `n` calendar months at fast speed, one snapshot after each (the stepping of diff/e2e_utility_cut.lua: the clock keeps
-- running between the months), then paused; returns the last snapshot.
local function run_fast(n, prefix)
  call("SimSpeedFast")
  local last
  local k = 1
  while k <= n do
    local ok = months(1)
    expect(ok, "the date did not move in " .. prefix .. k)
    if not ok then break end
    last = look(string.format("%s%02d", prefix, k))
    k = k + 1
  end
  call("SimSpeedPause")
  frames(2)
  return last
end

-- The powered cells and the wired cells of a box, from the power simulator's own per-cell answer.
local function power_of(x1, z1, x2, z2)
  local p, w = 0, 0
  local x = x1
  while x <= x2 do
    local z = z1
    while z <= z2 do
      local a, b = port("power", x, z)
      p = p + (a or 0)
      w = w + (b or 0)
      z = z + 1
    end
    x = x + 1
  end
  return p, w
end

main(function()
  case("regress.sat_02_power_water_blackout_recovery.plant_and_tower_cut_recovery", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    if not play_new_city("Timbuktu", "small") then return end
    local st = call("PlaceLot", COAL, 8, 4, 0, false, false)
    expect_eq(st, 0, "PlaceLot coal plant")
    frames(5)
    expect_eq(call("PlaceNetwork", "Road", 11, 6, 11, 40, false), 0, "PlaceNetwork road")
    frames(5)
    expect_eq(call("PlaceZone", 1, 12, 6, 15, 40), 0, "PlaceZone residential")
    frames(5)
    expect_eq(call("PlaceZone", 8, 7, 6, 10, 40), 0, "PlaceZone industrial")
    frames(5)
    step_net("Pipe", 16, 6, 16, 12, "pipe")
    step_lot("tower", 17, 6, 0, "tower")
    local s0 = look("m00")
    expect_eq(snapnum(s0, "power_plants"), 1, "one plant before the first month")

    -- Four months of growth.
    local grown = run_fast(4, "g")
    if not grown then return end
    expect_eq(snapnum(grown, "powered"), 56, "powered buildings after four months")
    expect_eq(snapnum(grown, "unpowered"), 0, "unpowered buildings after four months")
    expect_eq(snapnum(grown, "watered"), 18, "watered buildings after four months")
    expect_eq(snapnum(grown, "unwatered"), 38, "unwatered buildings after four months")
    expect_eq(snapnum(grown, "power_plants"), 1, "plants after four months")
    expect(snapnum(grown, "power_prod") > 0, "the plant produced nothing")
    expect_eq(count("Building", 12, 6, 15, 40), 36, "residential buildings after four months")
    expect_eq(count("Building", 7, 6, 10, 40), 19, "industrial buildings after four months")

    -- The blackout and the drought: the plant and the tower go.
    step_demolish(9, 2, 12, 5, "demolish.plant")
    step_demolish(17, 6, 17, 6, "demolish.tower")
    expect_eq(count("Building", 9, 2, 12, 5), 0, "the plant is still standing")
    expect_eq(count("Building", 17, 6, 17, 6), 0, "the tower is still standing")
    local cut = run_fast(1, "c")
    if not cut then return end
    expect_eq(snapnum(cut, "powered"), 0, "powered buildings in the blackout")
    expect_eq(snapnum(cut, "unpowered"), 55, "unpowered buildings in the blackout")
    expect_eq(snapnum(cut, "watered"), 0, "watered buildings in the drought")
    expect_eq(snapnum(cut, "unwatered"), 55, "unwatered buildings in the drought")
    expect_eq(snapnum(cut, "power_plants"), 0, "plants in the blackout")
    expect_eq(snapnum(cut, "power_prod"), 0, "production in the blackout")
    expect_eq(count("Building", 12, 6, 15, 40), 36, "residential buildings in the first blackout month")
    expect_eq(count("Building", 7, 6, 10, 40), 19, "industrial buildings in the first blackout month")

    -- The recovery: the same plant and tower, built again where they stood.
    expect_eq(call("PlaceLot", COAL, 8, 4, 0, false, false), 0, "the plant built again")
    frames(5)
    step_lot("tower", 17, 6, 0, "tower2")
    expect(count("Building", 9, 2, 12, 5) >= 1, "no plant after the rebuild")
    local back = run_fast(2, "r")
    if not back then return end
    expect_eq(snapnum(back, "power_plants"), 1, "plants after the recovery")
    expect(snapnum(back, "power_prod") > 0, "the rebuilt plant produced nothing")
    expect(snapnum(back, "powered") >= 55, "powered buildings after the recovery: " .. snapnum(back, "powered"))
    expect(snapnum(back, "unpowered") < snapnum(cut, "unpowered"), "no building got its power back")
    expect(snapnum(back, "watered") >= 18, "watered buildings after the recovery: " .. snapnum(back, "watered"))
    expect(snapnum(back, "unwatered") < snapnum(cut, "unwatered"), "no building got its water back")
    expect(count("Building", 12, 6, 15, 40) >= 36, "residential buildings were lost in the recovery")
    expect(count("Building", 7, 6, 10, 40) >= 19, "industrial buildings were lost in the recovery")
    leave_city()
  end)

  case("regress.sat_02_power_water_blackout_recovery.power_line_cut_isolates", function()
    if not port_has("power") then return skip("port only: the cells are read through sc4test.power") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.debt = true
    PLAY.speed = argval("speed", "fast")
    -- The plant at 9..12 x 2..5; a line x = 11 from z = 6 (under the plant) to z = 20, laid as three pieces: the plant's
    -- side (z 6..8), the span to cut (z 9..16) and the far side (z 17..20); a block of homes at the end of the line
    -- (10..12 x 21..23) and another one that no wire reaches (30..32 x 21..23). The span is a piece of its own because
    -- a Demolish rectangle takes a power line piece only when it holds one of its poles, and then the whole piece; it
    -- is eight cells long because power crosses a gap of a few cells (the power simulator's neighbourhood radius), so
    -- a narrow cut would leave the far side lit.
    step_lot("coal", 9, 2, 0, "plant")
    step_net("PowerLine", 11, 6, 11, 8, "line.plant_side")
    step_net("PowerLine", 11, 9, 11, 16, "line.span")
    step_net("PowerLine", 11, 17, 11, 20, "line.far_side")
    step_zone(1, 10, 21, 12, 23, "zone.C")
    step_zone(1, 30, 21, 32, 23, "zone.D")
    if not advance_month() then return fail_at(1, "the date did not move in the first month") end
    local p, w = power_of(9, 2, 12, 5)
    expect_eq(p, 16, "powered cells of the plant")
    p, w = power_of(11, 6, 11, 20)
    expect_eq(p, 15, "powered cells of the whole line")
    p, w = power_of(10, 21, 12, 23)
    expect_eq(p, 9, "powered cells of the block at the end of the line")
    p, w = power_of(30, 21, 32, 23)
    expect_eq(p, 0, "powered cells of the block no wire reaches")

    -- Cut the span z 9..16 out of the line.
    local before = count({ "PowerPole", "PowerLine" }, 11, 9, 11, 16)
    expect(before >= 1, "no wire in the cut cells before the cut")
    local wire_plant = count({ "PowerPole", "PowerLine" }, 11, 6, 11, 8)
    local wire_far = count({ "PowerPole", "PowerLine" }, 11, 17, 11, 20)
    local st, cost = call("Demolish", 11, 9, 11, 16, "None")
    expect_eq(st, 0, "Demolish of the span")
    expect(type(cost) == "number" and cost > 0, "the Demolish of the span answered no cost: " .. tostring(cost))
    frames(5)
    expect_eq(count({ "PowerPole", "PowerLine" }, 11, 9, 11, 16), 0, "wire left in the cut cells")
    expect_eq(count({ "PowerPole", "PowerLine" }, 11, 6, 11, 8), wire_plant, "wire of the plant's side after the cut")
    expect_eq(count({ "PowerPole", "PowerLine" }, 11, 17, 11, 20), wire_far, "wire of the far side after the cut")
    if not advance_month() then return fail_at(1, "the date did not move in the cut month") end
    p = power_of(9, 2, 12, 5)
    expect_eq(p, 16, "powered cells of the plant after the cut")
    p = power_of(11, 6, 11, 8)
    expect_eq(p, 3, "powered cells of the line on the plant's side of the cut")
    p = power_of(11, 17, 11, 20)
    expect_eq(p, 0, "powered cells of the line beyond the cut")
    p = power_of(10, 21, 12, 23)
    expect_eq(p, 0, "powered cells of the block beyond the cut")

    -- Lay the span again.
    expect_eq(call("PlaceNetwork", "PowerLine", 11, 9, 11, 16, false), 0, "PlaceNetwork of the span again")
    frames(5)
    expect(count({ "PowerPole", "PowerLine" }, 11, 9, 11, 16) >= 1, "no wire after laying the span again")
    if not advance_month() then return fail_at(1, "the date did not move in the recovery month") end
    p = power_of(11, 6, 11, 20)
    expect_eq(p, 15, "powered cells of the whole line after laying it again")
    p = power_of(10, 21, 12, 23)
    expect_eq(p, 9, "powered cells of the block after laying the line again")
    p = power_of(30, 21, 32, 23)
    expect_eq(p, 0, "powered cells of the lonely block at the end")
    leave_city()
  end)
end)
