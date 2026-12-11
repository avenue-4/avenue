-- scenarios/diff/seaport_a.lua: the PZ12x6 seaport on a new Timbuktu small city. A seaport only
-- stands on the shore, so a case first probes the border of the map (every facing, every few
-- cells, all four sides) with PlaceLot and records how many tries the game refused and the one it
-- accepted; a case whose probe finds no shore records "no coast site" and goes on. One
-- hypothesis per case:
--   inland_refusal: a seaport in the middle of the land, all four facings (every answer recorded).
--   shore_place: stage 1 on the first accepted shore site, cost and buildings, 2 months.
--   shore_unfunded / shore_full: its departments at 0 and 1.
--   shore_demolish: bulldozed after 2 months, refund recorded, 1 month.
--   stage2_place / stage3_place: the stage 2 and 3 lots on the shore, 2 months.
--   industry_cap: with a coal plant, a road and an industrial zone, the industrial demands after
--     the port stands (cap relief).
-- Run: tools/sc4diff.py scenarios/diff/seaport_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "seaport_a.inland_refusal", "seaport_a.shore_place", "seaport_a.shore_unfunded", "seaport_a.shore_full", "seaport_a.shore_demolish", "seaport_a.stage2_place", "seaport_a.stage3_place", "seaport_a.industry_cap" })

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

-- Border spots: every facing, 8 cells apart, near the four map sides.
local function border_spots()
  local spots = {}
  local f = 0
  while f <= 3 do
    local p = 2
    while p <= 50 do
      table.insert(spots, { p, 1, f })
      table.insert(spots, { p, 56, f })
      table.insert(spots, { 1, p, f })
      table.insert(spots, { 56, p, f })
      p = p + 8
    end
    f = f + 1
  end
  return spots
end

local function port_case(name, pat, fraction, months, gone, industry)
  case(name, function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = dept_table()
    if industry then before = build_town() end
    local at = try_lot(pat, "port", border_spots())
    value("placed", at ~= nil and 1 or 0)
    if at == nil then note("no coast site") end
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

main(function()
  case("seaport_a.inland_refusal", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    look("start")
    local f = 0
    while f <= 3 do
      local at = try_lot("PZ12x6_SeaportP1", "inland.f" .. f, { { 28, 28, f } })
      value("inland.placed.f" .. f, at ~= nil and 1 or 0)
      f = f + 1
    end
    look("m00")
    run_months(1)
    leave_city()
  end)
  port_case("seaport_a.shore_place", "PZ12x6_SeaportP1", nil, 2, false, false)
  port_case("seaport_a.shore_unfunded", "PZ12x6_SeaportP1", 0, 2, false, false)
  port_case("seaport_a.shore_full", "PZ12x6_SeaportP1", 1, 2, false, false)
  port_case("seaport_a.shore_demolish", "PZ12x6_SeaportP1", nil, 2, true, false)
  port_case("seaport_a.stage2_place", "PZ12x6_SeaportP2", nil, 2, false, false)
  port_case("seaport_a.stage3_place", "PZ12x6_SeaportP3", nil, 2, false, false)
  port_case("seaport_a.industry_cap", "PZ12x6_SeaportP1", nil, 3, false, true)
end)
