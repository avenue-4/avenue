-- scenarios/regress/sat_05_zoning_growth_and_demolish.lua: residential, commercial and industrial zones with a road,
-- power and water grow lots; the bulldozer takes them away again.
--   zone_costs_exact: three zones placed in a new city, each charged exactly its cells times the zone's price;
--   grow_then_bulldoze_every_zone: a town grown four months (lots per zone class counted), then its residential,
--     commercial and industrial lots demolished: no lot developed, every zone still zoned, nothing charged;
--   bulldoze_then_regrow: the residential and part of the industrial lots demolished without dezoning, four more
--     months: the industrial zone builds again.
-- Behaviour: PlaceZone charges the price of every cell it covers (10 for residential and commercial, 20 for light
--   industry) at once; a lot grows on a zoned cell with road access, power and water; the Demolish command answers the
--   cost of clearing a box and removes every building in it but leaves the zone (and charges nothing: only the
--   bulldozer tool's mouse-up does), so the lots go back to the "zoned, empty" state.
-- Why: the town and the steps are those of diff/demolish_matrix.lua, whose counts the original game produced twice
--   (evidence/original-snapshots/demolish_matrix.demolish_developed_lots.txt and ...demolish_rubble_and_regrow.txt);
--   every exact number below is a value of those recordings.
-- Port only (the dump, the funds and the zone charge check are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_05
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Coal plant, road x = 11, three zones, a pipe and a tower (the town of diff/demolish_matrix.lua).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 17, "zone.R")
  step_zone(4, 12, 24, 15, 31, "zone.Cs")
  step_zone(8, 7, 6, 10, 28, "zone.ID")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

-- A snapshot and the buildings of the whole city.
local function look(tag)
  local s = snapshot(tag)
  local n = count("Building", 0, 0, 63, 63)
  value(tag .. ".buildings", n)
  return s, n
end

-- Months first..last, each one looked at; returns the last snapshot and building count.
local function run_months(first, last)
  local s, n
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return nil
    end
    s, n = look("m" .. k)
    k = k + 1
  end
  return s, n
end

-- Demolish of a box: the status, the cost it answers and the funds it took; the buildings before and after.
local function bulldoze(x1, z1, x2, z2, tag)
  local f0 = play_funds()
  local b0 = count("Building", x1, z1, x2, z2)
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  local f1 = play_funds()
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  expect_eq(st, 0, "Demolish " .. tag)
  expect_eq(f0 - f1, 0, "Demolish " .. tag .. " took money (the command does not charge)")
  expect_eq(count("Building", x1, z1, x2, z2), 0, "buildings left after demolishing " .. tag)
  return b0, cost
end

main(function()
  -- The growing cases come first and in the order of diff/demolish_matrix.lua: the cases of a run share one region
  -- and user directory, and a city opened earlier in the run changes how the next new town grows (a town opened
  -- after zone_costs_exact grew 29 buildings in its first month instead of the original's 25).
  case("regress.sat_05_zoning_growth_and_demolish.grow_then_bulldoze_every_zone", function()
    if not port_has("dump") then return skip("port only: the lots are read from the state dump") end
    if not town() then return end
    local _, n0 = look("m0")
    expect_eq(n0, 2, "buildings before the first month: the plant and the tower")
    local s1, n1 = run_months(1, 1)
    expect_eq(n1, 25, "buildings after one month")
    local s4, n4 = run_months(2, 4)
    if not s4 then return end
    expect_eq(n4, 35, "buildings after four months")
    expect_eq(snapnum(s4, "lots_R_s3"), 16, "developed residential lots")
    expect_eq(snapnum(s4, "lots_C_s3"), 2, "developed commercial lots")
    expect_eq(snapnum(s4, "lots_I_s3"), 15, "developed industrial lots")
    expect_eq(snapnum(s4, "lots_X_s3"), 2, "developed lots of the plant and the tower")
    expect_eq(snapnum(s4, "lots_R_s1"), 0, "empty residential lots when every one is built")
    expect(snapnum(s4, "powered") > 0, "no powered building after four months")
    local funds = snapnum(s4, "funds")

    local br, cr = bulldoze(12, 6, 15, 17, "R")
    local bc, cc = bulldoze(12, 24, 15, 31, "C")
    local bi, ci = bulldoze(7, 6, 10, 28, "I")
    expect_eq(br, 16, "residential buildings demolished")
    expect_eq(bc, 2, "commercial buildings demolished")
    expect_eq(bi, 15, "industrial buildings demolished")
    expect_eq(cr, 1448, "cost answered for the residential box")
    expect_eq(cc, 211, "cost answered for the commercial box")
    expect_eq(ci, 1806, "cost answered for the industrial box")
    local sb, nb = look("bulldozed")
    expect_eq(nb, 2, "buildings left after the bulldozing: the plant and the tower")
    expect_eq(snapnum(sb, "funds"), funds, "the treasury moved over the bulldozing")
    expect_eq(snapnum(sb, "lots_R_s3"), 0, "developed residential lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_C_s3"), 0, "developed commercial lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_I_s3"), 0, "developed industrial lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_R_s1"), 16, "zoned empty residential lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_C_s1"), 14, "zoned empty commercial lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_I_s1"), 80, "zoned empty industrial lots after the bulldozing")
    expect_eq(snapnum(sb, "lots_X_s3"), 2, "developed lots of the plant and the tower after the bulldozing")
    expect_eq(snapnum(sb, "pop"), snapnum(s4, "pop"), "population moved before a month closed")
    leave_city()
  end)

  case("regress.sat_05_zoning_growth_and_demolish.bulldoze_then_regrow", function()
    if not port_has("dump") then return skip("port only: the lots are read from the state dump") end
    if not town() then return end
    look("m0")
    local s4, n4 = run_months(1, 4)
    if not s4 then return end
    local r4, i4 = snapnum(s4, "lots_R_s3"), snapnum(s4, "lots_I_s3")
    expect(r4 > 0, "no residential lot developed in four months")
    expect(i4 > 0, "no industrial lot developed in four months")
    local br = bulldoze(12, 6, 15, 17, "R")
    local bi = bulldoze(7, 6, 10, 17, "I")
    expect(br > 0, "no residential building to demolish")
    expect(bi > 0, "no industrial building to demolish in 7..10 x 6..17")
    local sr, nr = look("rubble")
    expect(nr <= n4 - br - bi, "buildings left after the bulldozing: " .. nr .. " of " .. n4 .. ", demolished " .. br + bi)
    expect_eq(snapnum(sr, "lots_R_s3"), 0, "developed residential lots after the bulldozing")
    expect_eq(snapnum(sr, "lots_R_s1"), r4, "residential lots zoned and empty after the bulldozing")
    expect(snapnum(sr, "lots_I_s3") < i4, "developed industrial lots did not fall after the bulldozing")
    local s8, n8 = run_months(5, 8)
    if not s8 then return end
    expect(n8 > nr, "no building grew back in four months: " .. nr .. " -> " .. n8)
    expect(snapnum(s8, "lots_I_s3") > snapnum(sr, "lots_I_s3"),
      "the industrial zone did not build again: " .. snapnum(sr, "lots_I_s3") .. " -> " .. snapnum(s8, "lots_I_s3"))
    leave_city()
  end)

  case("regress.sat_05_zoning_growth_and_demolish.zone_costs_exact", function()
    if not port_has("funds") then return skip("port only: the funds are the test kernel's") end
    if not play_new_city("Timbuktu", "small") then return end
    local f0 = play_funds()
    local st, cost = costed("PlaceZone", 1, 12, 6, 15, 17)
    expect_eq(st, 0, "PlaceZone residential")
    expect_eq(cost, 48 * 10, "residential zone, 4 x 12 cells")
    st, cost = costed("PlaceZone", 4, 12, 24, 15, 31)
    expect_eq(st, 0, "PlaceZone commercial")
    expect_eq(cost, 32 * 10, "commercial zone, 4 x 8 cells")
    st, cost = costed("PlaceZone", 8, 7, 6, 10, 28)
    expect_eq(st, 0, "PlaceZone industrial")
    expect_eq(cost, 92 * 20, "industrial zone, 4 x 23 cells")
    expect_eq(f0 - play_funds(), 480 + 320 + 1840, "funds taken by the three zones")
    leave_city()
  end)
end)
