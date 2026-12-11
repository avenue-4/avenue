-- scenarios/regress/sat_18_civic_cap_relief_and_landmarks.lua: what lifts a town's residential ceiling (jobs next to the
--   homes) and what the civic lots (a park, a plaza, a library, a school, a museum) do to the land value and the
--   people around them.
--   the same homes zone (x 12..15, z 6..20) beside a coal plant and a road, in four towns run for twelve months:
--     homes_only, homes_with_jobs, homes_with_civic, and the civic lots placed on their own first;
--   civic_lots_stand_and_refuse_overlap: the five civic lots and the answers the game gives for them;
--   jobs_lift_the_residential_cap: homes with industry and shops beside them against homes alone;
--   civic_lots_lift_land_value_and_people: homes with the civic lots against homes alone;
--   civic_lots_cost_money: the civic lots leave the town poorer than the town without them.
-- Behaviour: PlaceLot answers 0 for a free site and a building stands on it, and refuses (not 0) a site a civic lot
--   already holds; a homes zone with no jobs stays small and grows when industry and shops stand beside it (more
--   people, shops standing); the civic lots lift the average land value of the town many times over and bring more people
--   to the same homes zone; they are paid for once, so the funds end lower than the town without them.
-- Why: the layout and the lots are those of diff/zoning_landmarks.lua and diff/zoning_demand_caps_r.lua (homes alone,
--   capped by the missing jobs), whose values the original game produced twice
--   (evidence/original-snapshots/diff.zoning.landmarks.txt: the park, plaza, library, school and museum placed with
--   status 0 and a building each, 12 homes standing with 24 shops at month 12; diff.zoning.demand_caps_r.txt: the
--   homes zone alone ends with 94 people). Only the placement answers and the orderings are checked here.
-- Port only (the dump's population, land value and funds are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_18
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- What each town reads at month 12, filled by the town cases.
local TOWNS = {}

local CIVIC = {
  { "park", 16, 8 }, { "plaza", 16, 12 }, { "library", 16, 22 }, { "school", 16, 26 }, { "Museum", 16, 30 },
}

local function civic_lots()
  local i = 1
  while CIVIC[i] do
    step_lot(CIVIC[i][1], CIVIC[i][2], CIVIC[i][3], 0, CIVIC[i][1])
    i = i + 1
  end
end

local function town(jobs, civic)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 20, "zoneR")
  if jobs then
    step_zone(8, 7, 6, 10, 40, "zoneI")
    step_zone(4, 12, 21, 15, 34, "zoneC")
  end
  if civic then civic_lots() end
  return true
end

-- One town for twelve months.
local function play(name, jobs, civic)
  case("regress.sat_18_civic_cap_relief_and_landmarks." .. name, function()
    if not port_has("dump") then return skip("port only: population, land value and funds are read from the state dump") end
    if not town(jobs, civic) then return end
    local k = 1
    while k <= 12 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        return
      end
      k = k + 1
    end
    local s = snapshot("m12")
    if not s then return end
    local t = {
      pop = snapnum(s, "pop"),
      homes = count("Building", 12, 6, 15, 20),
      lotsR = lots_of(s, "R"),
      lotsC = lots_of(s, "C"),
      landvalue = snapnum(s, "landvalue"),
      funds = snapnum(s, "funds"),
    }
    expect(t.pop > 0, "nobody lives in the town after twelve months")
    expect(t.homes > 0, "no home stands in the homes zone after twelve months")
    value("pop", t.pop)
    TOWNS[name] = t
    leave_city()
  end)
end

main(function()
  case("regress.sat_18_civic_cap_relief_and_landmarks.civic_lots_stand_and_refuse_overlap", function()
    if not town(false, true) then return end
    -- Each civic lot stands on its own site (step_lot already expects status 0 and a building); the two-by-two plaza
    -- covers its cells and nothing else.
    expect_eq(count("Building", 16, 12, 17, 13), 1, "buildings on the plaza site")
    expect_eq(count("Building", 16, 8, 17, 9), 1, "buildings on the park site")
    expect_eq(count("Building", 16, 10, 17, 11), 0, "buildings on the free ground between the park and the plaza")
    -- A second plaza over the first is refused and adds no building.
    step_lot("plaza", 16, 12, 0, "plaza.again", 2)
    expect_eq(count("Building", 16, 12, 17, 13), 1, "buildings on the plaza site after the refused lot")
    leave_city()
  end)

  play("homes_only", false, false)
  play("homes_with_jobs", true, false)
  play("homes_with_civic", false, true)

  case("regress.sat_18_civic_cap_relief_and_landmarks.jobs_lift_the_residential_cap", function()
    if not port_has("dump") then return skip("port only: population and lot counts are read from the state dump") end
    local a, b = TOWNS.homes_only, TOWNS.homes_with_jobs
    if not expect(a ~= nil and b ~= nil, "a town of the two did not finish its twelve months") then return end
    expect(b.pop > a.pop, "people with jobs beside the homes " .. b.pop .. " are not above the homes alone " .. a.pop)
    expect_eq(a.lotsC, 0, "shop lots in the homes only town")
    expect(b.lotsC > 0, "no shop lot in the town with jobs beside the homes")
    expect(b.lotsR >= a.lotsR, "homes lots with jobs " .. b.lotsR .. " are below the homes alone " .. a.lotsR)
  end)

  case("regress.sat_18_civic_cap_relief_and_landmarks.civic_lots_lift_land_value_and_people", function()
    if not port_has("dump") then return skip("port only: population and land value are read from the state dump") end
    local a, c = TOWNS.homes_only, TOWNS.homes_with_civic
    if not expect(a ~= nil and c ~= nil, "a town of the two did not finish its twelve months") then return end
    expect(c.landvalue > a.landvalue, "land value with the civic lots " .. c.landvalue .. " is not above " .. a.landvalue)
    expect(c.landvalue >= a.landvalue * 5, "land value with the civic lots " .. c.landvalue .. " is not far above " .. a.landvalue)
    expect(c.pop > a.pop, "people with the civic lots " .. c.pop .. " are not above the homes alone " .. a.pop)
  end)

  case("regress.sat_18_civic_cap_relief_and_landmarks.civic_lots_cost_money", function()
    if not port_has("dump") then return skip("port only: the funds are read from the state dump") end
    local a, c = TOWNS.homes_only, TOWNS.homes_with_civic
    if not expect(a ~= nil and c ~= nil, "a town of the two did not finish its twelve months") then return end
    expect(c.funds < a.funds, "funds with the civic lots " .. c.funds .. " are not below the homes alone " .. a.funds)
  end)
end)
