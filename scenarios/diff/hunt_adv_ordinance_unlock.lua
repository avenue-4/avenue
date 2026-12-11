-- scenarios/diff/hunt_adv_ordinance_unlock.lua: when ordinances become available, month by month.
--   The ordinance simulator refreshes availability once a month, after it books the ordinance
--   income: an unavailable ordinance whose conditions now hold is made available, an available one
--   whose conditions fail is made unavailable (an ordinance that is on is switched off first, which
--   books its retraction money). An ordinance made available while already on is switched off
--   and on again, which books its enactment money a second time. Most ordinances only need their
--   year; a few add a city condition:
--     Neighborhood Watch needs at least one police station;
--     Junior Sports needs the parks department to have expenses;
--     Trash Presorting needs a recycling center with an effect;
--     Landfill Gas Recovery needs landfill in use and a landfill-gas power plant.
--   Placing a building changes nothing until the next monthly step, so the month each ordinance
--   flips and the money booked with it depend on the order of the monthly simulators.
-- Cases (the first is the clean one: later cases start from a different random state):
--   services: a town; after one month a police kiosk, two small parks and a recycling center.
--   watch_early: Neighborhood Watch switched on while it is unavailable, then a police kiosk is
--     placed, and two months later demolished again.
--   parks_unfunded: two small parks from the start with the parks department funded at 0, then
--     restored to full funding after three months.
-- Values: the availability and on state of every catalog ordinance after each step and month,
--   and a snapshot each month (funds, income and expense show the enactment money).
-- Run: tools/sc4diff.py scenarios/diff/hunt_adv_ordinance_unlock.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "hunt_adv_ordinance_unlock.services",
  "hunt_adv_ordinance_unlock.watch_early",
  "hunt_adv_ordinance_unlock.parks_unfunded",
})

local PARKS_DEPT = "8a4260a6"

-- Hex id of an ordinance from the catalog, by its name (nil when missing).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Availability and on state of every catalog ordinance, as the game reports them.
local function states(tag)
  local i = 1
  while SC4ORDINANCES[i] do
    local id = tonumber(SC4ORDINANCES[i][2], 16)
    local av, on = port("ordinance", id)
    value(tag .. "." .. SC4ORDINANCES[i][2], tostring(av) .. " " .. tostring(on))
    i = i + 1
  end
end

-- Coal plant, roads x=11 and x=21, residential zone between them, industrial zone west.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
end

local function small_parks()
  step_lot("park_small", 16, 12, 0, "park1")
  step_lot("park_small", 16, 30, 0, "park2")
end

-- `from`..`to` game months, the ordinance states and a snapshot after each.
local function run_months(from, to)
  local k = from
  while k <= to do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    local tag = string.format("m%02d", k)
    states(tag .. ".ord")
    snapshot(tag)
    k = k + 1
  end
  return true
end

local function open_town()
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.speed = argval("speed", "fast")
  build_town()
  return true
end

main(function()
  case("hunt_adv_ordinance_unlock.services", function()
    if not open_town() then return end
    states("m00.ord")
    snapshot("m00")
    if not run_months(1, 1) then return leave_city() end
    step_lot("kiosk", 20, 9, 0, "kiosk")
    small_parks()
    step_lot("recycling", 18, 25, 0, "recycling")
    states("placed.ord")
    run_months(2, 5)
    leave_city()
  end)
  case("hunt_adv_ordinance_unlock.watch_early", function()
    if not open_town() then return end
    local watch = oid("Ordinance - Neighborhood Watch")
    step_ordinances({ watch }, true, "watch_on")
    states("m00.ord")
    snapshot("m00")
    if not run_months(1, 1) then return leave_city() end
    step_lot("kiosk", 20, 9, 0, "kiosk")
    states("placed.ord")
    if not run_months(2, 3) then return leave_city() end
    step_demolish(20, 9, 20, 9, "kiosk_gone")
    states("demolished.ord")
    run_months(4, 5)
    leave_city()
  end)
  case("hunt_adv_ordinance_unlock.parks_unfunded", function()
    if not open_town() then return end
    small_parks()
    step_funding({ tonumber(PARKS_DEPT, 16) }, 0, "parks_zero")
    states("m00.ord")
    snapshot("m00")
    if not run_months(1, 3) then return leave_city() end
    step_funding({ tonumber(PARKS_DEPT, 16) }, 1, "parks_full")
    states("funded.ord")
    run_months(4, 5)
    leave_city()
  end)
end)
