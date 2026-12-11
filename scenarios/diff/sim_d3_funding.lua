-- scenarios/diff/sim_d3_funding.lua: the police department's funding percentage.
-- The same town as sim_d3_coverage (coal plant, road, growing R and I zones) with one local precinct
-- (and, in the last case, one kiosk) whose department is funded at 0, 50 and 100 percent from the
-- first day. In the original a station's protection is scaled by the funding: at 0 percent the officers
-- are not paid, the station protects almost nothing and costs no upkeep; at half funding it reaches
-- less far than at full funding; the monthly expense follows the percentage. The crime average, the
-- crimes of the month, land value (crime lowers it) and the monthly expense are compared each month.
-- The police department is found as the one whose ideal funding grew when the station was placed.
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
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({
  "sim_d3_funding.precinct_0",
  "sim_d3_funding.precinct_50",
  "sim_d3_funding.precinct_100",
  "sim_d3_funding.kiosk_0",
})

local COAL = tonumber("02000002", 16)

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

-- The departments whose ideal funding or expenses grew between two tables: the police
-- department(s) once a station was placed (no other service building is placed).
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

-- Funding fraction (0..1) for every department in `keys`.
local function set_police_funding(keys, fraction)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value("funding." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    i = i + 1
  end
  if not keys[1] then value("funding.none", "no department grew") end
end

-- The values compared every month: crime average, monthly crimes, land value, money, people.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".crimes", snapnum(s, "crimes"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  return s
end

-- Plan: coal plant (9..12 x 2..5), road x=11, R zone 12..15, I zone 7..10 (z 6..40), a second
-- road x=19 so a station east of the houses has street frontage. Returns the department table
-- taken before any station is placed.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

-- Runs `n` game months from the current state, one snapshot each.
local function run_months(n, first)
  local k = first or 1
  local last = (first or 1) + n - 1
  while k <= last do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    month_values(string.format("m%02d", k))
    k = k + 1
  end
  return true
end

-- One case: a new town, an optional station, optional funding, `months` months of snapshots.
local function play(name, lot, x, z, funding, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    local keys = {}
    if lot then
      step_lot(lot, x, z, 0, "station")
      keys = grown(before, dept_table())
      value("police.departments", table.getn(keys))
      if funding then set_police_funding(keys, funding) end
      value("station.buildings", count("Building", x, z, x + 3, z + 3))
    end
    month_values("m00")
    run_months(months)
    leave_city()
  end)
end
main(function()
  play("sim_d3_funding.precinct_0", "police", 16, 20, 0, 10)
  play("sim_d3_funding.precinct_50", "police", 16, 20, 0.5, 10)
  play("sim_d3_funding.precinct_100", "police", 16, 20, 1, 10)
  play("sim_d3_funding.kiosk_0", "kiosk", 17, 20, 0, 8)
end)
