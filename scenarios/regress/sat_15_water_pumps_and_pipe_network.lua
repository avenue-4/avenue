-- scenarios/regress/sat_15_water_pumps_and_pipe_network.lua: a water tower, a pumping station and the pipes between them
-- and the town: how much water a source gives, how far a pipe network carries it, and what stays dry when it does not
-- reach.
--   one town per layout, each run for three months and read at the end of month 1 and month 3 (a coal plant, road
--   x = 11 from z 16, homes x 12..15 and industry x 7..10 beside it, a source at 17,16 and a pipe along x = 16):
--     tower_capacity_and_pipes: one tower and a 15-cell pipe: capacity 2400, 17 pipes in the network, cells watered;
--     pump_capacity_beats_tower: the same town with a pumping station: far more capacity than the tower, and not
--       fewer watered cells; two towers give exactly twice one tower's capacity;
--     pipe_coverage_orders_the_dry_cells: tower with the full pipe, with a short pipe (z 16..20) and with no pipe:
--       the shorter the network the fewer the pipes and watered cells and the more the dry ones;
--     disconnected_pipe_leaves_cells_dry: the same pipe laid away from the tower (z 24..40, a gap of eight cells):
--       it counts as many pipes as the connected one but waters no more than the tower alone, and the connected
--       one waters more;
--     no_source_waters_nothing: the same town with a pipe and no tower: no capacity, no consumption, no cell watered.
-- Behaviour: a tower supplies a fixed capacity, a pumping station a larger one, two sources add up; a pipe waters the
--   cells beside it only while it joins a source; pipes that do not touch a source still count as pipes but carry no
--   water; with no source nothing is watered.
-- Why: the town, the pipe and the tower are those of diff/sim_d17_water_cut.lua, whose first month the original game
--   recorded twice (evidence/original-snapshots/sim_d17_water_cut.pipe_cut.txt): capacity 2400 and 17 pipes agree with
--   the values here, and sim_d17_water_cut.never_watered.txt gives capacity 0, no pipes and no cell watered for the
--   town with no source. The pump, short-pipe and gap layouts are those of diff/rosetta_water_dry_to_wet.lua's
--   isolated pump and partial pipe cases; only the orderings and the exact capacities are checked here.
-- Port only (capacity, consumption, pipes and watered cells are read from the state dump).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_15
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Roads, zones and the plant shared by every town.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

-- One town: `setup` lays its water; returns what the dump reads at the end of month 1 and of month 3, or nil.
local function town(tag, setup)
  if not base_city() then return nil end
  setup()
  local res = {}
  local k = 1
  while k <= 3 do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return nil
    end
    if k == 1 or k == 3 then
      local s = snapshot(tag .. ".m" .. k)
      if not s then return nil end
      local r = {}
      r.cap = snapnum(s, "water_cap")
      r.used = snapnum(s, "water_used")
      r.pipes = snapnum(s, "pipes")
      r.watered = snapnum(s, "watered")
      r.unwatered = snapnum(s, "unwatered")
      res[k] = r
    end
    k = k + 1
  end
  leave_city()
  return res
end

local function pipe_and_tower() step_net("Pipe", 16, 16, 16, 30, "pipe"); step_lot("tower", 17, 16, 0, "tower") end

local NEED = "port only: capacity, pipes and watered cells are read from the state dump"

main(function()
  case("regress.sat_15_water_pumps_and_pipe_network.tower_capacity_and_pipes", function()
    if not port_has("dump") then return skip(NEED) end
    local t = town("tower", pipe_and_tower)
    if not t then return end
    expect_eq(t[1].cap, 2400, "a water tower's capacity in month 1")
    expect_eq(t[1].pipes, 17, "pipes in the network of a 15-cell drag with a tower")
    expect_eq(t[3].pipes, 17, "pipes in the network in month 3")
    expect(t[3].cap > 2300 and t[3].cap <= 2400, "the tower's capacity in month 3 is " .. t[3].cap)
    expect(t[3].watered > 0, "no cell is watered by a tower with a pipe")
    expect(t[3].used > 0, "the town uses no water")
    expect(t[3].used < t[3].cap, "consumption " .. t[3].used .. " is not within the capacity " .. t[3].cap)
  end)

  case("regress.sat_15_water_pumps_and_pipe_network.pump_capacity_beats_tower", function()
    if not port_has("dump") then return skip(NEED) end
    local tower = town("tower", pipe_and_tower)
    local pump = town("pump", function() step_net("Pipe", 16, 16, 16, 30, "pipe"); step_lot("pump", 17, 16, 0, "pump") end)
    local two = town("two", function()
      step_net("Pipe", 16, 16, 16, 30, "pipe")
      step_lot("tower", 17, 16, 0, "tower")
      step_lot("tower", 17, 20, 0, "tower2")
    end)
    if not (tower and pump and two) then return end
    expect_eq(pump[1].cap, 20000, "a pumping station's capacity in month 1")
    expect(pump[1].cap > tower[1].cap * 5, "the pump " .. pump[1].cap .. " does not dwarf the tower " .. tower[1].cap)
    expect_eq(two[1].cap, 2 * tower[1].cap, "two towers give twice one tower's capacity")
    expect(pump[3].watered >= tower[3].watered, "the pump waters fewer cells than the tower")
    expect(two[3].watered >= tower[3].watered, "two towers water fewer cells than one")
  end)

  case("regress.sat_15_water_pumps_and_pipe_network.pipe_coverage_orders_the_dry_cells", function()
    if not port_has("dump") then return skip(NEED) end
    local full = town("full", pipe_and_tower)
    local short = town("short", function() step_net("Pipe", 16, 16, 16, 20, "pipe"); step_lot("tower", 17, 16, 0, "tower") end)
    local bare = town("bare", function() step_lot("tower", 17, 16, 0, "tower") end)
    if not (full and short and bare) then return end
    expect_eq(full[3].pipes, 17, "pipes of the full network")
    expect_eq(short[3].pipes, 7, "pipes of the short network")
    expect_eq(bare[3].pipes, 0, "pipes of the town with a tower and no pipe")
    expect(full[3].watered > short[3].watered, "full pipe waters " .. full[3].watered .. ", short pipe " .. short[3].watered)
    expect(short[3].watered > bare[3].watered, "short pipe waters " .. short[3].watered .. ", no pipe " .. bare[3].watered)
    expect(full[3].unwatered < short[3].unwatered, "dry cells: full " .. full[3].unwatered .. ", short " .. short[3].unwatered)
    expect(short[3].unwatered < bare[3].unwatered, "dry cells: short " .. short[3].unwatered .. ", none " .. bare[3].unwatered)
    expect(full[3].used > bare[3].used, "a town with its pipe uses no more water than one without")
  end)

  case("regress.sat_15_water_pumps_and_pipe_network.disconnected_pipe_leaves_cells_dry", function()
    if not port_has("dump") then return skip(NEED) end
    local joined = town("joined", pipe_and_tower)
    local gap = town("gap", function() step_net("Pipe", 16, 24, 16, 40, "pipe"); step_lot("tower", 17, 16, 0, "tower") end)
    local bare = town("bare", function() step_lot("tower", 17, 16, 0, "tower") end)
    if not (joined and gap and bare) then return end
    expect_eq(gap[3].pipes, 17, "the disconnected pipe is still 17 pipes")
    expect_eq(gap[3].pipes, joined[3].pipes, "the disconnected pipe counts as many pipes as the connected one")
    expect(joined[3].watered > gap[3].watered, "connected waters " .. joined[3].watered .. ", cut off " .. gap[3].watered)
    expect(joined[3].unwatered < gap[3].unwatered, "dry cells: connected " .. joined[3].unwatered .. ", cut off " .. gap[3].unwatered)
    expect(gap[3].watered <= bare[3].watered + 2, "the cut-off pipe waters " .. gap[3].watered .. " cells, the bare tower " .. bare[3].watered)
  end)

  case("regress.sat_15_water_pumps_and_pipe_network.no_source_waters_nothing", function()
    if not port_has("dump") then return skip(NEED) end
    local none = town("none", function() step_net("Pipe", 16, 16, 16, 30, "pipe") end)
    if not none then return end
    expect_eq(none[3].cap, 0, "water capacity of a town with no source")
    expect_eq(none[3].used, 0, "water consumption of a town with no source")
    expect_eq(none[3].watered, 0, "cells watered with no source")
    expect(none[3].unwatered > 0, "no dry cell in a town with no water")
  end)
end)
