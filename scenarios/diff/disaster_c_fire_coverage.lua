-- scenarios/diff/disaster_c_fire_coverage.lua: what drives a fire: flammability, the distance and
-- funding of the fire station, a second station, and two fires at once.
-- One hypothesis per case, all on the same small zoned town as disaster_b_recovery (coal plant,
-- road x=11, residential zone east of it, commercial and dirty industrial zones west of it), grown
-- for one month. Then the torch is lit and the town is followed for 360 frames at slow speed, with
-- snapshots at frames 60, 180 and 360. Fire is
-- deterministic in the sim state, so the cases compare the full snapshot (all grids, lot and
-- department hashes, occupants by type, funds, population, demands, mayor rating) and the
-- Building / Fire counts, never the rendered particle count.
-- There is no dispatch command in the scenario Lua (the engines are dispatched by the automata,
-- which stay paused in deterministic runs), so dispatch is isolated as one station vs two.
-- Cases:
--   flammability_no_water: fire in the industrial zone without water pipes.
--   flammability_watered: the same, with a pipe line and a water tower serving the zone.
--   station_near: a small station next to the fire cell.
--   station_far: the station about 30 cells south of the fire cell.
--   station_funding_50: station next to the fire cell, fire department at 50%.
--   station_funding_120: the same at 120% (over-funded).
--   dispatch_fire_truck: two stations (west and east of the fire) instead of one.
--   two_fires_simultaneous: two fires lit at opposite ends of the town.
-- Gate: all 8 cases are gated on the original's recording (recorded 2x, no nondeterministic keys).
-- Run: tools/sc4diff.py scenarios/diff/disaster_c_fire_coverage.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "disaster_c_fire_coverage.dispatch_fire_truck", "disaster_c_fire_coverage.flammability_no_water", "disaster_c_fire_coverage.flammability_watered", "disaster_c_fire_coverage.station_far", "disaster_c_fire_coverage.station_funding_120", "disaster_c_fire_coverage.station_funding_50", "disaster_c_fire_coverage.station_near", "disaster_c_fire_coverage.two_fires_simultaneous" })

local TORCH = "a9de8784" -- fire, as InvokeDisaster takes it
local DEPT_FIRE = "28f55a9f"

local RX, RZ = 13, 23 -- a cell inside the residential zone
local IX, IZ = 8, 30 -- a cell inside the industrial zone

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

local function ignite(x, z, tag)
  call("SetViewTarget", "cell", x, z)
  frames(30)
  local tool, why = port("invoke_disaster", tonumber(TORCH, 16))
  value("tool." .. tag, tostring(tool or why))
  frames(5)
  local ok, cwhy = port("map_click", x, z, "left")
  value("click." .. tag, tostring(ok or cwhy))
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

local function fire_funding(f, tag)
  step_funding({ tonumber(DEPT_FIRE, 16) }, f, tag)
end

-- Follows lit fires without waiting for the calendar: an active disaster holds the sim at slow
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

-- One case. o.setup(): before the growth month; o.fires: list of { x, z } cells lit in order while
-- paused (default one fire at the residential cell).
local function coverage(name, o)
  case("disaster_c_fire_coverage." .. name, function()
    if not play_new_city("Timbuktu", "small") then return end
    build_town()
    if o.setup then o.setup() end
    frames(10)
    if not month("g1") then return end
    snapshot("pre")
    counts("pre")
    local fires = o.fires or { { RX, RZ } }
    local i = 1
    while fires[i] do
      ignite(fires[i][1], fires[i][2], "f" .. i)
      i = i + 1
    end
    counts("lit")
    snapshot("lit")
    follow()
    leave_city()
  end)
end

-- A small station at top-left (x, z), department funded `f`.
local function station(x, z, tag)
  step_lot("fire", x, z, 0, tag)
end

main(function()
  coverage("flammability_no_water", { fires = { { IX, IZ } } })

  coverage("flammability_watered", {
    fires = { { IX, IZ } },
    setup = function()
      step_net("Pipe", 11, 6, 11, 40, "pipe")
      step_lot("tower", 12, 41, 0, "tower")
    end,
  })

  coverage("station_near", {
    setup = function()
      station(16, 22, "station")
      fire_funding(1, "fire_full")
    end,
  })

  coverage("station_far", {
    setup = function()
      station(16, 53, "station")
      fire_funding(1, "fire_full")
    end,
  })

  coverage("station_funding_50", {
    setup = function()
      station(16, 22, "station")
      fire_funding(0.5, "fire_half")
    end,
  })

  coverage("station_funding_120", {
    setup = function()
      station(16, 22, "station")
      fire_funding(1.2, "fire_over")
    end,
  })

  coverage("dispatch_fire_truck", {
    setup = function()
      station(16, 22, "station_east")
      station(2, 22, "station_west")
      fire_funding(1, "fire_full")
    end,
  })

  coverage("two_fires_simultaneous", {
    fires = { { RX, 10 }, { RX, 38 } },
  })
end)
