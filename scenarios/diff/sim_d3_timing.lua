-- scenarios/diff/sim_d3_timing.lua: when police arrive or leave.
-- The growing town of sim_d3_coverage, with the police changed part way: a precinct built only after four
-- months without any, a precinct whose department is cut to 0 percent after four months, one that starts
-- at 0 percent and is raised to 100 after four months, and two kiosks at the two ends of the town.
-- The original recomputes each station's protection from its current funding and staffing at the
-- start of every month, so crime falls (or comes back) the month after the change, not at once, and the
-- crime grid is averaged over the whole city. Crime average, monthly crimes, land value, funds and the
-- monthly income/expense are compared every month to catch a change that lands a month early or late.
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
  "sim_d3_timing.late_precinct",
  "sim_d3_timing.cut_funding",
  "sim_d3_timing.restore_funding",
  "sim_d3_timing.two_kiosks",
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

main(function()
  case("sim_d3_timing.late_precinct", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    month_values("m00")
    run_months(4)
    step_lot("police", 16, 20, 0, "station")
    local keys = grown(before, dept_table())
    value("police.departments", table.getn(keys))
    run_months(6, 5)
    leave_city()
  end)
  case("sim_d3_timing.cut_funding", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    step_lot("police", 16, 20, 0, "station")
    local keys = grown(before, dept_table())
    value("police.departments", table.getn(keys))
    month_values("m00")
    run_months(4)
    set_police_funding(keys, 0)
    run_months(6, 5)
    leave_city()
  end)
  case("sim_d3_timing.restore_funding", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    step_lot("police", 16, 20, 0, "station")
    local keys = grown(before, dept_table())
    value("police.departments", table.getn(keys))
    set_police_funding(keys, 0)
    month_values("m00")
    run_months(4)
    set_police_funding(keys, 1)
    run_months(6, 5)
    leave_city()
  end)
  case("sim_d3_timing.two_kiosks", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    step_lot("kiosk", 17, 10, 0, "kiosk1")
    step_lot("kiosk", 17, 34, 0, "kiosk2")
    local keys = grown(before, dept_table())
    value("police.departments", table.getn(keys))
    month_values("m00")
    run_months(10)
    leave_city()
  end)
end)
