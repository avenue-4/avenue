-- scenarios/diff/sim_d4_education.lua: schools, library, high school and college.
-- The town of sim_d3_funding with one education building beside the east road, funded fully or not at
-- all. The original's residential simulator keeps an education quality (EQ) grid and a health quality
-- (HQ) grid per tract, stores a funding percentage per service building, and has school strike logic;
-- how a funded or an unfunded building changes EQ is data-driven, so these cases record it instead of
-- asserting it. A second case per kind with the department cut to zero shows the monthly expense and EQ
-- of the cut city next to the funded one. EQ, HQ, life expectancy, population, funds, land value and
-- monthly income and expense are compared every month. The department is found as the one whose ideal
-- funding grew when the building was placed.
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
  "sim_d4_education.school_100",
  "sim_d4_education.school_0",
  "sim_d4_education.library_100",
  "sim_d4_education.library_0",
  "sim_d4_education.highschool_100",
  "sim_d4_education.college_100",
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

local function set_funding_of(keys, fraction, tag)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value(tag .. "." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    i = i + 1
  end
  if not keys[1] then value(tag .. ".none", "no department grew") end
end

-- The values compared every month.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  return s
end

-- Plan: coal plant (7..10 x 2..5), road x=11, R zone 12..15 and I zone 7..10 (z 6..40), a second road
-- x=21 so the service lots on x 16..20 (left free of zones) have street frontage. Returns the
-- department table taken before any service building is placed.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    month_values(string.format("m%02d", k))
    k = k + 1
  end
  return true
end

-- Places `role` against the east road at row z; returns the new department keys.
local function place_service(role, z, before, tag)
  local lot = lot_named(PLAY.LOTS[role] or role)
  local x = 21 - lot.w
  step_lot(role, x, z, 0, tag or role)
  local keys = grown(before, dept_table())
  value((tag or role) .. ".departments", table.getn(keys))
  return keys, x, lot
end

local function play(name, role, z, funding, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    local keys = place_service(role, z, before, "service")
    if funding then set_funding_of(keys, funding, "funding") end
    month_values("m00")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  play("sim_d4_education.school_100", "school", 20, 1, 10)
  play("sim_d4_education.school_0", "school", 20, 0, 8)
  play("sim_d4_education.library_100", "library", 20, 1, 10)
  play("sim_d4_education.library_0", "library", 20, 0, 8)
  play("sim_d4_education.highschool_100", "CV4x3_9-12LargeSchool", 20, 1, 10)
  play("sim_d4_education.college_100", "CV4x4_CityCollege", 20, 1, 10)
end)
