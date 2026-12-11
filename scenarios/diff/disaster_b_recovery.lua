-- scenarios/diff/disaster_b_recovery.lua: what a town looks like after a disaster, while it burns.
-- One hypothesis per case, all on the same small zoned town (coal plant, road, residential zone
-- east of the road, commercial and dirty industrial zones west of it) that grows for one month.
-- Then the disaster is lit with the god tab's item and a click on a cell, and the town is followed
-- for 360 frames at slow speed, with snapshots at frames 60, 180 and 360 (the case names keep their
-- historical "_3m" suffix). Fire is deterministic in the sim state on both binaries,
-- so the cases compare the full snapshot (every grid, the lot and department hashes, occupants by
-- type, funds, population, demands, mayor rating) and the Building / Fire counts; the rendered
-- particle count is not compared (it follows the wall clock).
-- Cases:
--   fire_no_station_3m: fire in the residential block, no fire station.
--   fire_small_station_3m: the same, a small fire station funded 100%.
--   fire_station_unfunded: the small station exists but its department is at 0% when the fire starts.
--   fire_large_station_3m: the same, a large (four engine) station funded 100%.
--   fire_industrial_zone: fire inside the dirty industrial zone, no station.
--   fire_smoke_detectors: Smoke Detectors ordinance on before the fire, no station.
--   fire_bulldoze_after: fire for 120 frames, then the burnt block is bulldozed, zoned again and
--     followed for one month.
--   riot_police_coverage: a riot in the residential block with a police station funded 100%.
-- Gate: all 8 cases are gated on the original's recording (recorded 2x, no nondeterministic keys).
-- Run: tools/sc4diff.py scenarios/diff/disaster_b_recovery.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "disaster_b_recovery.fire_bulldoze_after", "disaster_b_recovery.fire_industrial_zone", "disaster_b_recovery.fire_large_station_3m", "disaster_b_recovery.fire_no_station_3m", "disaster_b_recovery.fire_small_station_3m", "disaster_b_recovery.fire_smoke_detectors", "disaster_b_recovery.fire_station_unfunded", "disaster_b_recovery.riot_police_coverage" })

local TORCH = "a9de8784" -- fire, as InvokeDisaster takes it
local RIOT = "4a38206d"
local DEPT_FIRE = "28f55a9f"
local DEPT_POLICE = "a2963983"

local RX, RZ = 13, 23 -- a cell inside the residential zone
local IX, IZ = 8, 30 -- a cell inside the industrial zone

-- Hex id of an ordinance from the catalog, by its name (nil when missing).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Coal plant, road x=11, residential zone east of it, commercial and industrial zones west.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(4, 7, 6, 10, 22, "zoneC")
  step_zone(8, 7, 24, 10, 40, "zoneI")
end

local function counts(t)
  value(t .. ".fires", count("Fire") or "nil")
  value(t .. ".buildings", count("Building") or "nil")
  value(t .. ".buildings.R", count("Building", 12, 6, 15, 40) or "nil")
  value(t .. ".buildings.C", count("Building", 7, 6, 10, 22) or "nil")
  value(t .. ".buildings.I", count("Building", 7, 24, 10, 40) or "nil")
  value(t .. ".funds", play_funds())
  if port_has("disaster_state") then
    local on, locs, en = port("disaster_state")
    value(t .. ".ds", tostring(on) .. "/" .. tostring(locs) .. "/" .. tostring(en))
  end
end

-- Lights `id` on cell (x, z): invoke the item, click the cell, wait for the input to be consumed.
local function ignite(id, x, z)
  call("SetViewTarget", "cell", x, z)
  frames(30)
  local tool, why = port("invoke_disaster", tonumber(id, 16))
  value("tool." .. id, tostring(tool or why))
  frames(5)
  local ok, cwhy = port("map_click", x, z, "left")
  value("click." .. id, tostring(ok or cwhy))
  wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
  call("Cancel")
  frames(2)
end

local function month(tag)
  if not advance_month() then
    fail_at(1, "the date did not move at " .. tag)
    return false
  end
  snapshot(tag)
  counts(tag)
  return true
end

-- Follows a lit disaster without waiting for the calendar: an active disaster holds the sim at slow
-- speed, so a month can take 30000 frames. Runs fixed windows at slow speed (as disaster_a does)
-- with a snapshot at 60 (t1), 180 (t2) and 360 (t3) frames, then pauses.
local function follow()
  local windows = { 60, 120, 180 }
  call("SimSpeedSlow")
  local k = 1
  while windows[k] do
    frames(windows[k])
    snapshot("t" .. k)
    counts("t" .. k)
    k = k + 1
  end
  call("SimSpeedPause")
end

-- One case. o.setup(): runs before the growth month (stations); o.at_fire(): runs just before the
-- disaster; o.id, o.x, o.z: the disaster and its cell; o.after_lit(): replaces the fixed windows.
local function recovery(name, o)
  case("disaster_b_recovery." .. name, function()
    if not play_new_city("Timbuktu", "small") then return end
    build_town()
    if o.setup then o.setup() end
    frames(10)
    if not month("g1") then return end
    snapshot("pre")
    counts("pre")
    if o.at_fire then o.at_fire() end
    ignite(o.id or TORCH, o.x or RX, o.z or RZ)
    counts("lit")
    snapshot("lit")
    if o.after_lit then
      if not o.after_lit() then return end
    else
      follow()
    end
    leave_city()
  end)
end

local function small_station() step_lot("fire", 16, 22, 0, "station") end

main(function()
  recovery("fire_no_station_3m", {})

  recovery("fire_small_station_3m", {
    setup = function()
      small_station()
      step_funding({ tonumber(DEPT_FIRE, 16) }, 1, "fire_full")
    end,
  })

  recovery("fire_station_unfunded", {
    setup = small_station,
    at_fire = function() step_funding({ tonumber(DEPT_FIRE, 16) }, 0, "fire_zero") end,
  })

  recovery("fire_large_station_3m", {
    setup = function()
      step_lot("CV3x2_4engineStationHouse", 16, 22, 0, "station_large")
      step_funding({ tonumber(DEPT_FIRE, 16) }, 1, "fire_full")
    end,
  })

  recovery("fire_industrial_zone", { x = IX, z = IZ })

  recovery("fire_smoke_detectors", {
    at_fire = function()
      local id = oid("Ordinance - Smoke Detectors")
      if id then step_ordinances({ id }, true, "smoke_on") end
    end,
  })

  recovery("fire_bulldoze_after", {
    after_lit = function()
      call("SimSpeedSlow")
      frames(120)
      call("SimSpeedPause")
      snapshot("burn")
      counts("burn")
      step_demolish(12, 18, 15, 28, "bulldoze")
      step_zone(1, 12, 18, 15, 28, "rezone")
      counts("cleared")
      return month("m01")
    end,
  })

  recovery("riot_police_coverage", {
    id = RIOT,
    setup = function()
      step_lot("police", 16, 22, 0, "precinct")
      step_funding({ tonumber(DEPT_POLICE, 16) }, 1, "police_full")
    end,
  })
end)
