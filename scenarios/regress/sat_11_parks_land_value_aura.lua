-- scenarios/regress/sat_11_parks_land_value_aura.lua: parks plopped beside a residential zone raise the land value
-- around them, and the bigger the parks the more.
--   parks_raise_land_value: the same town three times: no park, three small flower gardens along the east edge of the
--     homes, and a row of two 2x2 greens, a plaza and a flower park along the same edge. Each town is read at the end
--     of months 1 to 4 (the average land value of the dump and the month's expense), and the three are compared in
--     the same months;
--   park_plop_is_charged_and_stands: the parks of the second town are each one building on its lot and cost the city
--     money: the funds after the plop are lower than before it and every park lot answers status 0.
-- Behaviour: a park adds an effect to the land value map around its lot at the land value map's next refresh (by
--   the end of the first month, before the homes have grown and with none without parks), a park costs upkeep every
--   month, and a larger park lot spreads a stronger effect: with parks the average land value of
--   the town is higher than without in every month, and with the big parks higher than with the small ones.
-- Why: the town and the steps are those of diff/sim_d5_parks.lua, whose values the original game produced twice
--   (evidence/original-snapshots/sim_d5_parks.control.txt, .small_parks.txt, .big_parks.txt): average land value 0, 13,
--   13 right after the plop and after month 1; 89, 116, 124 after month 2; 83, 139, 180 after month 3; 83, 139, 161 after month 4; month
--   expense 259, 274, 349 in the months after the plop. The checks below are only the orderings of those numbers, not
--   the numbers themselves, so a different city size or growth does not break them.
-- Port only (the dump, the funds and the land value record are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_11
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Coal plant on 9..12 x 12..15 powers the residential zone x 12..15 z 16..44 through the road x = 11.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  return true
end

-- The parks of each town along the east edge of the homes (x 16).
local function small_parks()
  step_lot("park_small", 16, 20, 0, "park1")
  step_lot("park_small", 16, 28, 0, "park2")
  step_lot("park_small", 16, 36, 0, "park3")
end

local function big_parks()
  step_lot("park", 16, 18, 0, "park1")
  step_lot("plaza", 16, 22, 0, "plaza")
  step_lot("park", 16, 26, 0, "park2")
  step_lot("ParkFlowerGarden3", 16, 30, 0, "park3")
end

-- Builds a town with `parks` (a function or nil) and reads the plop and months 1 to 4. Returns { [0..4] = snapshot }.
local function run_town(parks, tag)
  if not base_city() then return nil end
  if parks then parks() end
  local snaps = {}
  snaps[0] = snapshot(tag .. ".m0")
  local k = 1
  while k <= 4 do
    if not advance_month() then
      fail_at(1, "the date did not move in " .. tag .. " month " .. k)
      leave_city()
      return nil
    end
    snaps[k] = snapshot(tag .. ".m" .. k)
    k = k + 1
  end
  leave_city()
  return snaps
end

main(function()
  case("regress.sat_11_parks_land_value_aura.parks_raise_land_value", function()
    if not port_has("dump") then return skip("port only: the land value is read from the state dump") end
    local control = run_town(nil, "control")
    if not control then return end
    local small = run_town(small_parks, "small")
    if not small then return end
    local big = run_town(big_parks, "big")
    if not big then return end

    -- At the end of the first month, before the homes have grown: no park means no land value yet, any park means
    -- some. (Right after the plop it depends on whether the land value map has been refreshed on the day the plop
    -- lands on, so the plop itself is not read.)
    expect_eq(snapnum(control[0], "landvalue"), 0, "land value of the town with no park, before any month")
    expect_eq(snapnum(control[1], "landvalue"), 0, "land value of the town with no park after the first month")
    expect(snapnum(small[1], "landvalue") > snapnum(control[1], "landvalue"),
      "the small parks added no land value in the first month: " .. snapnum(small[1], "landvalue"))
    expect(snapnum(big[1], "landvalue") > snapnum(control[1], "landvalue"),
      "the big parks added no land value in the first month: " .. snapnum(big[1], "landvalue"))

    -- Months 2, 3 and 4: parks are worth more than no parks, big parks more than small ones.
    local k = 2
    while k <= 4 do
      local c, s, b = snapnum(control[k], "landvalue"), snapnum(small[k], "landvalue"), snapnum(big[k], "landvalue")
      value("landvalue.m" .. k, c .. " " .. s .. " " .. b)
      expect(s > c, "month " .. k .. ": land value with small parks " .. s .. " is not above the town without parks " .. c)
      expect(b > c, "month " .. k .. ": land value with big parks " .. b .. " is not above the town without parks " .. c)
      expect(b > s, "month " .. k .. ": land value with big parks " .. b .. " is not above small parks " .. s)
      k = k + 1
    end

    -- Parks cost upkeep every month, big ones more.
    k = 1
    while k <= 4 do
      local c, s, b = snapnum(control[k], "month_expense"), snapnum(small[k], "month_expense"),
        snapnum(big[k], "month_expense")
      expect(c > 0, "month " .. k .. ": the town without parks had no expense at all")
      expect(s > c, "month " .. k .. ": expense with small parks " .. s .. " is not above the town without parks " .. c)
      expect(b > s, "month " .. k .. ": expense with big parks " .. b .. " is not above small parks " .. s)
      k = k + 1
    end
  end)

  case("regress.sat_11_parks_land_value_aura.park_plop_is_charged_and_stands", function()
    if not port_has("funds") then return skip("port only: the funds are read through the test kernel") end
    if not base_city() then return end
    local lots = {
      { "park", 16, 18, 2, 2 }, { "plaza", 16, 22, 2, 2 }, { "park", 16, 26, 2, 2 },
      { "ParkFlowerGarden3", 16, 30, 3, 3 }, { "park_small", 16, 36, 1, 1 },
    }
    local i = 1
    while lots[i] do
      local role, x, z, w, d = lots[i][1], lots[i][2], lots[i][3], lots[i][4], lots[i][5]
      local f0 = play_funds()
      -- step_lot answers the status (0 expected) and checks a building inside the footprint.
      local placed = step_lot(role, x, z, 0, "lot" .. i)
      local f1 = play_funds()
      expect(placed, "the park lot " .. role .. " at " .. x .. "," .. z .. " was not placed")
      expect(f1 < f0, "the park lot " .. role .. " cost nothing: funds " .. tostring(f0) .. " -> " .. tostring(f1))
      expect_eq(count("Building", x, z, x + w - 1, z + d - 1), 1, "buildings on the " .. role .. " lot at " .. x .. "," .. z)
      i = i + 1
    end
    expect_eq(count("Building", 16, 18, 19, 40), 5, "park buildings along the east edge")
    leave_city()
  end)
end)
