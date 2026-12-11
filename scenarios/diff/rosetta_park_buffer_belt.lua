-- scenarios/diff/rosetta_park_buffer_belt.lua: a belt of parks between homes and polluting industry on the same
--   side of the road, of different widths, and a plaza inside a commercial block. Parks raise the desirability and
--   land value around them and the industry's air pollution lowers it; the belt changes the distance between the
--   two and what fills it.
--   no_belt: homes on rows 16..29, medium-density industry on rows 30..44, touching;
--   belt_one_row: homes on rows 16..28, four small parks on row 29, industry from row 30;
--   belt_three_rows: homes on rows 16..26, two 2x2 parks on rows 27..28 and four small parks on row 29;
--   plaza_in_commercial_core: homes on rows 16..29, shops on rows 30..35 and 38..44, two 2x2 plazas on rows 36..37.
--   Each month records the snapshot (land value, the pollution and land value grids, demand, lots), the funds and
--   the buildings of the homes and of the far block. The parks' sites are cells the zones grow on in the other
--   scenarios; their statuses are recorded, and the case expects at least one park of its belt placed.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_park_buffer_belt.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- PlaceLot of a catalog lot whose site the original has not answered yet: the status and the buildings in its
-- footprint are recorded, nothing is expected. true when it was placed.
local function try_lot(role, x1, z1, facing, tag)
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not expect(lot ~= nil, "no catalog lot for " .. role) then return false end
  facing = facing or 0
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", lot.id, x1 + math.floor(w / 2), z1 + math.floor(d / 2), facing, false, false)
  frames(2)
  value(tag, tostring(st) .. " " .. lot.name .. " " .. x1 .. "," .. z1 .. " " .. w .. "x" .. d)
  value(tag .. ".buildings", count("Building", x1, z1, x1 + w - 1, z1 + d - 1))
  return st == 0
end

-- The far block of the case (industry or shops), for the building counts.
local FAR = { 30, 44 }
local HOMES = { 16, 29 }

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.homes", count("Building", 12, HOMES[1], 15, HOMES[2]))
  value(tag .. ".buildings.far", count("Building", 12, FAR[1], 15, FAR[2]))
  if s then
    value(tag .. ".landvalue", tostring(s.landvalue))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Coal plant, road x = 11 from z = 16, a pipe and a tower; the zones and parks are the case's.
local function town(homes_last)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  HOMES = { 16, homes_last }
  FAR = { 30, 44 }
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- Four small parks along row z, x = 12..15; how many were placed.
local function park_row(z, tag)
  local n, x = 0, 12
  while x <= 15 do
    if try_lot("park_small", x, z, 0, tag .. "." .. x) then n = n + 1 end
    x = x + 1
  end
  return n
end

local function play_out()
  look("m0")
  run_months(1, 6)
  leave_city()
end

main(function()
  case("rosetta_park_buffer_belt.no_belt", function()
    if not town(29) then return end
    step_zone(1, 12, 16, 15, 29, "zone.R")
    step_zone(8, 12, 30, 15, 44, "zone.I")
    play_out()
  end)

  case("rosetta_park_buffer_belt.belt_one_row", function()
    if not town(28) then return end
    local n = park_row(29, "belt")
    value("belt.placed", n)
    expect(n > 0, "no park of the one-row belt was placed")
    step_zone(1, 12, 16, 15, 28, "zone.R")
    step_zone(8, 12, 30, 15, 44, "zone.I")
    play_out()
  end)

  case("rosetta_park_buffer_belt.belt_three_rows", function()
    if not town(26) then return end
    local n = 0
    if try_lot("park", 12, 27, 0, "belt.big.12") then n = n + 1 end
    if try_lot("park", 14, 27, 0, "belt.big.14") then n = n + 1 end
    n = n + park_row(29, "belt")
    value("belt.placed", n)
    expect(n > 0, "no park of the three-row belt was placed")
    step_zone(1, 12, 16, 15, 26, "zone.R")
    step_zone(8, 12, 30, 15, 44, "zone.I")
    play_out()
  end)

  case("rosetta_park_buffer_belt.plaza_in_commercial_core", function()
    if not town(29) then return end
    local n = 0
    if try_lot("plaza", 12, 36, 0, "plaza.12") then n = n + 1 end
    if try_lot("plaza", 14, 36, 0, "plaza.14") then n = n + 1 end
    value("plaza.placed", n)
    expect(n > 0, "no plaza was placed in the commercial block")
    step_zone(1, 12, 16, 15, 29, "zone.R")
    step_zone(5, 12, 30, 15, 35, "zone.C.north")
    step_zone(5, 12, 38, 15, 44, "zone.C.south")
    play_out()
  end)
end)
