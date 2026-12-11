local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("transport")
use("invariants")

-- Unpaused for `n` frames, then paused again (advance_month leaves the city paused; SimSpeedPause toggles).
local function run(n)
  call("SimSpeedFast")
  frames(n)
  call("SimSpeedPause")
  frames(2)
end

-- Still in the city and the port's own consistency check (a no-op in the original).
local function sound(tag)
  expect(in_city(), tag .. ": the city is gone")
  check_invariants()
end

-- A finite number: not nil, not NaN (x ~= x), not absurdly large.
local function finite(x)
  local n = tonumber(x)
  return n ~= nil and n == n and n > -1e12 and n < 1e12
end

-- The growth layout of diff/growth.lua: coal plant 9..12 x 2..5, road x=11, R x 12..15, I x 7..10, water x=16.
local function town()
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
end

local function fresh(case_name)
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  return true
end

-- The department ids of the last dump (`dept <hex>` records).
local function departments()
  local ids, lines = {}, {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids, lines end
  local f = io.open(path, "r")
  if not f then return ids, lines end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then
      table.insert(ids, tonumber(k, 16))
      table.insert(lines, line)
    end
  end
  f:close()
  return ids, lines
end

-- scenarios/regress/edge_08_dezone_rezone_cycle.lua: R and C zones grown for a month, half of each de-zoned (PlaceZone
-- 0), the freed cells re-zoned to industrial and to a higher residential density, two more months. The occupants
-- must be replaced cleanly: every building lies on a zoned cell afterwards (the invariants find a building left
-- without its lot) and the city keeps running.
-- Checked: the month of growth passes; a cell of the de-zoned half is no longer zoned right after the de-zone and is
-- zoned again right after the rezone (port cell probe); after the months the zoned lots of all three classes exist (residential upzoned and
-- rezoned, commercial north half kept, industrial new) and both months passed.
main(function()
  case("regress.edge_08_dezone_rezone_cycle", function()
    if not fresh() then return end
    step_lot("coal", 9, 2, 0, "plant")
    step_net("Road", 11, 6, 11, 40, "road")
    step_net("Road", 20, 6, 20, 40, "road2")
    step_zone(1, 12, 6, 15, 40, "zoneR")
    step_zone(4, 16, 6, 19, 40, "zoneC")
    step_net("Pipe", 21, 6, 21, 12, "pipe")
    step_lot("tower", 22, 6, 0, "tower")
    local grew = advance_month()
    value("grow", tostring(grew))
    expect(grew, "the month of growth did not pass")
    snapshot("grown")
    value("R.before", count("Building", 12, 6, 15, 40))
    value("C.before", count("Building", 16, 6, 19, 40))
    -- The probe cells of the two southern halves: zone cells, off the streets the zone tool laid through the blocks
    -- (rows z = 30 and 37 and column x = 15 there are street; the street count must not change over the cycle).
    local streets = snapnum(snapshot("zoned"), "net3")
    if port_has("cell") then
      expect_eq(port("cell", 13, 31), "zone", "the residential cell 13,31 before the de-zone")
      expect_eq(port("cell", 17, 31), "zone", "the commercial cell 17,31 before the de-zone")
    end
    -- De-zone the southern half of both.
    step_zone(0, 12, 24, 15, 40, "dezoneR")
    step_zone(0, 16, 24, 19, 40, "dezoneC")
    frames(10)
    value("R.afterdezone", count("Building", 12, 24, 15, 40))
    if port_has("cell") then
      expect(port("cell", 13, 31) ~= "zone", "the de-zoned residential cell 13,31 is still zoned")
      expect(port("cell", 17, 31) ~= "zone", "the de-zoned commercial cell 17,31 is still zoned")
    end
    -- Rezone: industrial over the old commercial half, high density R over the old R half; the north half of R up.
    step_zone(8, 16, 24, 19, 40, "rezoneI")
    step_zone(3, 12, 24, 15, 40, "rezoneR3")
    step_zone(2, 12, 6, 15, 22, "upzoneR2")
    if port_has("cell") then
      expect_eq(port("cell", 13, 31), "zone", "cell 13,31 after the rezone")
      expect_eq(port("cell", 17, 31), "zone", "cell 17,31 after the rezone")
    end
    expect_eq(snapnum(snapshot("rezoned"), "net3"), streets, "street cells after the de-zone and the rezone")
    local m = 1
    local last = nil
    while m <= 2 do
      local moved = advance_month()
      value("moved." .. m, tostring(moved))
      expect(moved, "the date did not move in month " .. m .. " after the rezone")
      last = snapshot("m" .. m)
      m = m + 1
    end
    if last then
      expect(lots_of(last, "R") > 0, "no residential lots after the rezone")
      expect(lots_of(last, "C") > 0, "no commercial lots: the north half was never de-zoned")
      expect(lots_of(last, "I") > 0, "no industrial lots after the rezone to industrial")
    end
    value("I.final", count("Building", 16, 24, 19, 40))
    value("R3.final", count("Building", 12, 24, 15, 40))
    sound("dezone/rezone cycle")
  end)
end)
finish()
