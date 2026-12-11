-- scenarios/diff/hunt_fix_opera_house.lua: the Opera House as an education building.
-- The Opera House's building exemplar carries the school capacity property with 1200 seats, so the
-- original's residential simulator treats it like a school: every month it finds the tracts in its
-- radius, counts the students it serves there and writes the staff ratio (capacity over served
-- students) and the grade ratio that the education quotient is built from. With only 1200 seats
-- it serves a big city poorly and pulls the education down; a community fix (live play only)
-- gives it 25000 seats. With fixes off the port must write exactly the original's values here.
-- The reward is placed with the lot placement command (its lot configuration Rw3x4_OperaHouse_032B
-- of SimCity_1.dat, not in the civic catalog); the command's answer is recorded, so a refusal
-- (the reward is locked) must be the same on both sides.
--   opera_with_school: a K-8 school and the Opera House east of the houses (the clean first case).
--   opera_only: only the Opera House.
--   school_only: only the K-8 school (the baseline).
-- Compared each month: EQ, HQ, LE, population, funds, expense, demand, buildings, the budget
-- departments and the residential population grids of the dump.
-- Run: tools/sc4diff.py scenarios/diff/hunt_fix_opera_house.lua
-- Arguments: the prelude's, region:<name> (Timbuktu).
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
  "hunt_fix_opera_house.opera_only",
  "hunt_fix_opera_house.opera_with_school",
  "hunt_fix_opera_house.school_only",
})

-- The Opera House lot configuration (SimCity_1.dat, 3x4 cells).
local OPERA = { id = tonumber("2a4946fb", 16), w = 3, d = 4, name = "Rw3x4_OperaHouse_032B" }

-- PlaceLot of the Opera House with its top-left cell at (x, z); the status is recorded, a refusal
-- is not a failure. Returns the status.
local function place_opera(x, z, facing)
  guard()
  local w, d = OPERA.w, OPERA.d
  if facing == 1 or facing == 3 then w, d = d, w end
  local st = call("PlaceLot", OPERA.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  value("opera.place", tostring(st) .. " " .. x .. "," .. z .. " " .. w .. "x" .. d)
  frames(2)
  value("opera.buildings", count("Building", x, z, x + w - 1, z + d - 1))
  return st
end

-- The department records and the residential grids of the dump.
local GRIDS = { respop1 = true, respop2 = true, respop3 = true, landvalue_total = true }

local function dump_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".rows", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".rows", "dump unreadable")
    return
  end
  for line in f:lines() do
    local _, _, d = string.find(line, "^dept (%x+) ")
    if d then value(tag .. ".dept." .. d, line) end
    local _, _, g, h = string.find(line, "^grid (%S+) %S+ %S+ (%x+)")
    if g and GRIDS[g] then value(tag .. ".grid." .. g, h) end
  end
  f:close()
end

-- Coal plant, road x=11, a second road x=19 for the lots east of the houses, residential zone
-- 12..15, commercial zone 16..18 (z 6..20) and industrial zone 7..10 (z 6..40).
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(4, 16, 6, 18, 20, "zoneC")
  step_zone(8, 7, 6, 10, 40, "zoneI")
end

-- The values compared every month.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dR2", snapnum(s, "dR2"))
  value(tag .. ".dR3", snapnum(s, "dR3"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  dump_rows(tag)
  return s
end

-- One case: a new town, the school and/or the Opera House east of road x=19, `months` months.
local function play(name, school, opera, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    build_town()
    if school then step_lot("school", 20, 22, 3, "school") end
    if opera then place_opera(20, 10, 3) end
    month_values("m00")
    local k = 1
    while k <= months do
      if not advance_month() then
        note("month " .. k .. " did not complete")
        break
      end
      month_values(string.format("m%02d", k))
      k = k + 1
    end
    leave_city()
  end)
end

main(function()
  play("hunt_fix_opera_house.opera_with_school", true, true, 10)
  play("hunt_fix_opera_house.opera_only", false, true, 10)
  play("hunt_fix_opera_house.school_only", true, false, 10)
end)
