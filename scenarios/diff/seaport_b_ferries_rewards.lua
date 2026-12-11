-- scenarios/diff/seaport_b_ferries_rewards.lua: ferries on the shore and special civic lots beside
-- a growing residential zone of a new Timbuktu small city. The shipped lot catalog has no marina,
-- reward or landmark lot, so the special buildings are the passenger ferry, the ferry terminal and
-- the civic lots with the strongest neighbourhood effects. A ferry only stands on the shore, so a
-- case first probes the map border (every facing, all four sides) and records the tries; a case
-- whose probe finds no shore records "no coast site" and goes on. One hypothesis per case, every
-- one watched for 3 months (cost, expense, income, demands, grids and mayor rating through the
-- snapshot):
--   ferry_passenger_shore: Utils1x2_passengerferry on the first accepted shore site.
--   ferry_terminal_shore: Utils3x3_ferry_terminal on the first accepted shore site.
--   ferry_inland_refusal: both ferry lots in the middle of the land, all four facings.
--   jail_nimby: the jail beside the residential zone.
--   museum_yimby: the science, history and art museum beside the residential zone.
--   city_college_yimby: the city college beside the residential zone.
--   deluxe_precinct_crime: the deluxe precinct beside the residential zone (crime).
--   parking_lot_traffic: the parking lot beside the residential zone.
-- Run: tools/sc4diff.py scenarios/diff/seaport_b_ferries_rewards.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "seaport_b.city_college_yimby", "seaport_b.deluxe_precinct_crime", "seaport_b.ferry_inland_refusal", "seaport_b.ferry_passenger_shore", "seaport_b.ferry_terminal_shore", "seaport_b.jail_nimby", "seaport_b.museum_yimby", "seaport_b.parking_lot_traffic" })
-- Gate: to be enabled after 2x original recording.

local DEMANDS = { ["00001810"] = true, ["00001820"] = true, ["00001830"] = true,
  ["00003800"] = true, ["00003810"] = true, ["00003820"] = true, ["00003830"] = true,
  ["00004800"] = true, ["00004900"] = true, ["00004a00"] = true, ["00004b00"] = true,
  ["00004c00"] = true }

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
    if g then value(tag .. ".grid." .. g, h) end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", play_funds())
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dCs1", snapnum(s, "dCs1"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  dump_rows(tag)
  return s
end

-- Coal plant, road x=11, residential zone x12..15, light industry x7..10.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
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

-- A ferry lot on the shore of the town, 3 months.
local function shore_case(name, pat)
  case(name, function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    local at = try_lot(pat, "ferry", border_spots())
    value("placed", at ~= nil and 1 or 0)
    if at == nil then note("no coast site") end
    look("m00")
    run_months(3)
    leave_city()
  end)
end

-- One special civic lot at 17,12 on the free ground east of the residential zone, 3 months.
local function civic_case(name, pat)
  case(name, function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    local at = try_lot(pat, "lot", { { 17, 12, 0 } })
    value("placed", at ~= nil and 1 or 0)
    look("m00")
    run_months(3)
    leave_city()
  end)
end

main(function()
  shore_case("seaport_b.ferry_passenger_shore", "Utils1x2_passengerferry")
  shore_case("seaport_b.ferry_terminal_shore", "Utils3x3_ferry_terminal")
  case("seaport_b.ferry_inland_refusal", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    look("start")
    local f = 0
    while f <= 3 do
      local a = try_lot("Utils1x2_passengerferry", "inland.pf.f" .. f, { { 28, 28, f } })
      value("inland.pf.placed.f" .. f, a ~= nil and 1 or 0)
      local b = try_lot("Utils3x3_ferry_terminal", "inland.ft.f" .. f, { { 28, 40, f } })
      value("inland.ft.placed.f" .. f, b ~= nil and 1 or 0)
      f = f + 1
    end
    look("m00")
    run_months(1)
    leave_city()
  end)
  civic_case("seaport_b.jail_nimby", "CV3x4_Jail")
  civic_case("seaport_b.museum_yimby", "CV2x3_ScienceHistoryArtMuseum")
  civic_case("seaport_b.city_college_yimby", "CV4x4_CityCollege")
  civic_case("seaport_b.deluxe_precinct_crime", "CV3x4_DeluxePrecinct")
  civic_case("seaport_b.parking_lot_traffic", "Utils3x3_Parkinglot")
end)
