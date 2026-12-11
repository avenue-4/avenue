-- scenarios/diff/hunt_fix_landing_strip.lua: an airport landing strip's monthly demand effect and
-- its removal.
-- Every month the original's airport developer works out each airport lot's efficiency from its
-- trips, its stage's trip capacity and the department's funding, and applies the lot's usage
-- (trips over capacity) to the demand simulator as an occupant effect, moving it from the usage
-- it applied last month to the new one under the lot's building type (the airport's jobs and the
-- industrial cap relief come from it); it remembers the applied usage. A lot whose efficiency
-- falls to the threshold, or that has no funding, after 90 days is marked as in bad condition.
-- When the lot is removed, the effect is taken back to zero and the stored usage cleared.
-- When a port grows to its next stage the original swaps the lot without taking the old stage's
-- effect back, so the stored usage is later removed under the new stage's building type and the
-- first stage's effect stays forever; a community fix takes it back first. Growth needs far more
-- trips than a new small town makes, so this file records the original's monthly demand rows
-- (the residential, commercial and industrial caps and the connection demands) and the budget
-- departments around the parts that every airport goes through: placement, monthly effect,
-- funding cut, demolition.
--   strip_then_demolish: a landing strip east of the town, demolished after month 4 (the clean
--     first case).
--   strip_unfunded: a landing strip whose department is set to 0% (bad condition after 90 days).
-- Run: tools/sc4diff.py scenarios/diff/hunt_fix_landing_strip.lua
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
  "hunt_fix_landing_strip.strip_then_demolish",
  "hunt_fix_landing_strip.strip_unfunded",
})

-- The demand rows recorded: residential caps, commercial and industrial connection demands and
-- caps (the demand ids of the dump).
local DEMANDS = { ["00001810"] = true, ["00001820"] = true, ["00001830"] = true,
  ["00003800"] = true, ["00003810"] = true, ["00003820"] = true, ["00003830"] = true,
  ["00004800"] = true, ["00004900"] = true, ["00004a00"] = true, ["00004b00"] = true,
  ["00004c00"] = true }

-- { department key = { ideal, expenses } } read from the dump's department records.
local function dept_table()
  local t = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return t end
  local f = io.open(path, "r")
  if not f then return t end
  for line in f:lines() do
    local _, _, k, ideal, exp = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then t[k] = { tonumber(ideal) or 0, tonumber(exp) or 0 } end
  end
  f:close()
  return t
end

-- The departments whose ideal funding or expenses grew between two tables (the airport's).
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

-- The demand rows above, every department row and the air traffic grid hash of the dump.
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
    local _, _, id = string.find(line, "^demand (%x+) ")
    if id and DEMANDS[id] then value(tag .. ".demand." .. id, line) end
    local _, _, d = string.find(line, "^dept (%x+) ")
    if d then value(tag .. ".dept." .. d, line) end
    local _, _, g, h = string.find(line, "^grid (%S+) %S+ %S+ (%x+)")
    if g == "traffic_air" then value(tag .. ".grid." .. g, h) end
  end
  f:close()
end

-- Coal plant, road x=11, a second road x=19 (z 6..50) for the strip east of it, joined to the
-- first by a road along z=41, residential zone 12..15 and industrial zone 7..10 (z 6..40).
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 50, "road2")
  step_net("Road", 11, 41, 19, 41, "link")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

-- PlaceLot of the landing strip facing west onto road x=19 (18 x 6 cells once turned), tried at
-- a few rows; every answer is recorded. Returns the top-left cell of the placed lot, or nil.
local function place_strip()
  guard()
  local lot = lot_named("PZ4x16_AirportLandingstrip1")
  if not expect(lot ~= nil, "no catalog lot for the landing strip") then return nil end
  local w, d = lot.d, lot.w
  local rows = { 30, 22, 12, 42 }
  local i = 1
  while rows[i] do
    local x, z = 20, rows[i]
    local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), 3, false, false)
    value("strip.place." .. i, tostring(st) .. " " .. x .. "," .. z .. " " .. w .. "x" .. d)
    frames(2)
    if st == 0 then
      value("strip.buildings", count("Building", x, z, x + w - 1, z + d - 1))
      return { x, z, w, d }
    end
    i = i + 1
  end
  return nil
end

-- The values compared every month.
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".dIR", snapnum(s, "dIR"))
  value(tag .. ".dID", snapnum(s, "dID"))
  value(tag .. ".dIM", snapnum(s, "dIM"))
  value(tag .. ".dCs1", snapnum(s, "dCs1"))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  dump_rows(tag)
  return s
end

-- One case: a new town and the strip; the strip's department set to `fraction` (when given),
-- the strip demolished after month `gone` (when given), `months` months.
local function play(name, fraction, gone, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    local at = place_strip()
    local keys = grown(before, dept_table())
    value("departments", table.getn(keys))
    if fraction then
      local i = 1
      while keys[i] do
        local ok = port("set_funding", tonumber(keys[i], 16), fraction)
        value("funding." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
        i = i + 1
      end
    end
    look("m00")
    local k = 1
    while k <= months do
      if at and gone and k == gone + 1 then
        step_demolish(at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1, "demolish.strip")
        value("strip.left", count("Building", at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1))
        look("gone")
      end
      if not advance_month() then
        note("month " .. k .. " did not complete")
        break
      end
      look(string.format("m%02d", k))
      k = k + 1
    end
    leave_city()
  end)
end

main(function()
  play("hunt_fix_landing_strip.strip_then_demolish", nil, 4, 8)
  play("hunt_fix_landing_strip.strip_unfunded", 0, nil, 6)
end)
