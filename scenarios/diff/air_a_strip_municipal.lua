-- scenarios/diff/air_a_strip_municipal.lua: the two small airports, placed east of a town whose
-- road x=19 serves them, one hypothesis per case: the placement answer and cost, the departments
-- the airport adds, the budget funding at 0%, 50% and 100%, the monthly demand effect on the
-- industrial cap relief, the refund (or not) of the bulldozer, and the refusal of a site on the
-- town's own zone or without a road.
--   strip_place: PZ4x16 landing strip stage 1, 2 months.
--   strip_over_zone: the strip dropped onto the residential zone (site taken).
--   strip_no_road: the strip in an empty new city, far from any road.
--   municipal_place: PZ6x27 municipal airport stage 1, 2 months.
--   municipal_unfunded / municipal_half / municipal_full: its departments at 0, 0.5 and 1.
--   municipal_demolish: bulldozed after 2 months, then 1 month.
--   strip_and_municipal: both on the same road, side by side.
-- Run: tools/sc4diff.py scenarios/diff/air_a_strip_municipal.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "air_a_strip_municipal.strip_place", "air_a_strip_municipal.strip_over_zone", "air_a_strip_municipal.strip_no_road", "air_a_strip_municipal.municipal_place", "air_a_strip_municipal.municipal_unfunded", "air_a_strip_municipal.municipal_half", "air_a_strip_municipal.municipal_full", "air_a_strip_municipal.municipal_demolish", "air_a_strip_municipal.strip_and_municipal" })

local DEMANDS = { ["00001810"] = true, ["00001820"] = true, ["00001830"] = true,
  ["00003800"] = true, ["00003810"] = true, ["00003820"] = true, ["00003830"] = true,
  ["00004800"] = true, ["00004900"] = true, ["00004a00"] = true, ["00004b00"] = true,
  ["00004c00"] = true }

-- { department key = { ideal, expenses } } read from the dump department records.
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

-- The departments whose ideal funding or expenses grew between two tables.
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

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

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", play_funds())
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".dIR", snapnum(s, "dIR"))
  value(tag .. ".dID", snapnum(s, "dID"))
  value(tag .. ".dIM", snapnum(s, "dIM"))
  value(tag .. ".dCs1", snapnum(s, "dCs1"))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  dump_rows(tag)
  return s
end

-- Coal plant, road x=11 and x=19 (joined along z=41), zones R x12..15 and I x7..10.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 50, "road2")
  step_net("Road", 11, 41, 19, 41, "link")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

-- PlaceLot of the catalog lot named `pat` tried at each { x, z, facing } spot (top-left cell of
-- the footprint after the facing swap); every answer, the funds taken and the buildings are
-- recorded. Returns { x, z, w, d } of the first placed lot, or nil.
local function try_lot(pat, tag, spots)
  guard(300000)
  local lot = lot_named(pat)
  if lot == nil then
    value(tag .. ".lot", "missing")
    return nil
  end
  local i = 1
  while spots[i] do
    local x, z, f = spots[i][1], spots[i][2], spots[i][3]
    local w, d = lot.w, lot.d
    if f == 1 or f == 3 then w, d = d, w end
    local before = play_funds()
    local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), f, false, false)
    value(tag .. ".try" .. i, tostring(st) .. " " .. x .. "," .. z .. " f" .. f .. " " .. w .. "x" .. d)
    if st == 0 then
      frames(2)
      local after = play_funds()
      if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
      value(tag .. ".buildings", count("Building", x, z, x + w - 1, z + d - 1))
      return { x, z, w, d }
    end
    i = i + 1
  end
  return nil
end

-- Sets every listed department to `fraction` and records the answers.
local function fund(keys, fraction)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value("funding." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    i = i + 1
  end
end

local function run_months(n)
  local k = 1
  while k <= n do
    if not advance_month() then
      note("month " .. k .. " did not complete")
      return false
    end
    look(string.format("m%02d", k))
    k = k + 1
  end
  return true
end

local function demolish_at(at, tag)
  local before = play_funds()
  local st, cost = call("Demolish", at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1, "None")
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  if before ~= nil and after ~= nil then value(tag .. ".funds_delta", after - before) end
  value(tag .. ".left", count("Building", at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1))
end

-- One airport case: town, the lot at the first accepted spot, its departments set to `fraction`
-- (when given), `months` months, then the lot demolished when `gone` is set.
local function airport_case(name, pat, spots, fraction, months, gone)
  case(name, function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = build_town()
    local at = try_lot(pat, "lot", spots)
    local keys = grown(before, dept_table())
    value("departments", table.getn(keys))
    if fraction then fund(keys, fraction) end
    look("m00")
    run_months(months)
    if at and gone then
      demolish_at(at, "demolish")
      look("gone")
      run_months(1)
    end
    leave_city()
  end)
end

-- East of road x=19: facing 3 (west) and facing 0, a few rows.
local STRIP_SPOTS = { { 20, 30, 3 }, { 20, 22, 3 }, { 20, 12, 3 }, { 20, 42, 3 }, { 20, 20, 0 } }
local MUNI_SPOTS = { { 20, 12, 3 }, { 20, 30, 3 }, { 20, 8, 0 }, { 20, 20, 0 } }

main(function()
  airport_case("air_a_strip_municipal.strip_place", "PZ4x16_AirportLandingstrip1", STRIP_SPOTS, nil, 2, false)
  case("air_a_strip_municipal.strip_over_zone", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    local at = try_lot("PZ4x16_AirportLandingstrip1", "lot", { { 12, 20, 0 }, { 12, 20, 3 } })
    value("placed", at ~= nil and 1 or 0)
    look("m00")
    run_months(1)
    leave_city()
  end)
  case("air_a_strip_municipal.strip_no_road", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    look("start")
    local at = try_lot("PZ4x16_AirportLandingstrip1", "lot", { { 30, 30, 0 }, { 30, 30, 3 }, { 10, 10, 0 } })
    value("placed", at ~= nil and 1 or 0)
    look("m00")
    run_months(1)
    leave_city()
  end)
  airport_case("air_a_strip_municipal.municipal_place", "PZ6x27_AirportMunicipal1", MUNI_SPOTS, nil, 2, false)
  airport_case("air_a_strip_municipal.municipal_unfunded", "PZ6x27_AirportMunicipal1", MUNI_SPOTS, 0, 2, false)
  airport_case("air_a_strip_municipal.municipal_half", "PZ6x27_AirportMunicipal1", MUNI_SPOTS, 0.5, 2, false)
  airport_case("air_a_strip_municipal.municipal_full", "PZ6x27_AirportMunicipal1", MUNI_SPOTS, 1, 2, false)
  airport_case("air_a_strip_municipal.municipal_demolish", "PZ6x27_AirportMunicipal1", MUNI_SPOTS, nil, 2, true)
  case("air_a_strip_municipal.strip_and_municipal", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = build_town()
    try_lot("PZ4x16_AirportLandingstrip1", "strip", { { 20, 42, 3 }, { 20, 36, 3 } })
    try_lot("PZ6x27_AirportMunicipal1", "muni", { { 20, 6, 3 }, { 20, 8, 0 } })
    value("departments", table.getn(grown(before, dept_table())))
    look("m00")
    run_months(2)
    leave_city()
  end)
end)
