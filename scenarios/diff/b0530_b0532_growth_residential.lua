-- scenarios/diff/b0530_b0532_growth_residential.lua (B0530, B0532): the growth and residential decisions of a small
-- town, call for call, against the original's recordings of the same recipe (the town of sim_d4_mixed.lua, case
-- steady, months 1-4: evidence/original-residential/q_res_mixed.lua):
--   - every tract developer Grow pass to 2000-04-09 (IsLotSuitable calls, candidate scores and order, picked lot
--     configurations, built buildings): evidence/original-growth/sim_d4_mixed.steady.months1-3.txt;
--   - every DoPopulationChange that touches a tract with population, EQ or HQ, every school and hospital coverage
--     map, ComputeOccupantGrade and GetPopulationServed to 2000-05-10:
--     evidence/original-residential/sim_d4_mixed.steady.months1-4.txt.
-- The port writes the same lines through sc4test.sim_trace (crates/sc4test/src/sim_trace.rs) and
-- sc4test.sim_trace_check names the first line where the two runs part (date, tract, call, field).
-- On the original the case only plays the recipe (its lines come from the runner's probe, SC4E2E_GROWLOG=1 and
-- SC4E2E_RESLOG=1).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local IS_PORT = sc4test ~= nil and sc4test.binary == "port"
local EVIDENCE = SC4L.dir .. "/../evidence/"
-- The last day of each recording: the growth one stops before the month-3 snapshot day (2000-04-10), the
-- residential one ends with the month-4 snapshot day (2000-05-10).
local GROWTH_LAST, RESIDENTIAL_LAST = 2451644, 2451675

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

local function play(name, fraction)
  case(name, function()
    if IS_PORT then
      -- Argument trace_dir:<dir> keeps the port's raw lines there (default: the dump directory).
      local dir = argval("trace_dir", nil)
      expect(port("sim_trace", "grow", dir and (dir .. "/grow.trace.txt")), "sim_trace grow")
      expect(port("sim_trace", "res", dir and (dir .. "/res.trace.txt")), "sim_trace res")
    end
    if not play_new_city(argval("region", "Timbuktu"), "small") then
      expect(false, "the new city did not open: no trace to compare")
      return
    end
    local before = build_town()
    local keys = {}
    local plan = { { "clinic", 8 }, { "school", 11 }, { "library", 15 }, { "hospital", 19 }, { "CV4x4_CityCollege", 24 } }
    local i = 1
    while plan[i] do
      local k = place_service(plan[i][1], plan[i][2], before, "svc" .. i)
      local j = 1
      while k[j] do
        table.insert(keys, k[j])
        j = j + 1
      end
      before = dept_table()
      i = i + 1
    end
    set_funding_of(keys, 1, "funding.start")
    month_values("m00")
    run_months(1, 4)
    if IS_PORT then
      local ok, why = port("sim_trace_check", "grow",
        EVIDENCE .. "original-growth/sim_d4_mixed.steady.months1-3.txt", GROWTH_LAST)
      expect(ok, "B0530 growth decisions as the original's: " .. tostring(why))
      ok, why = port("sim_trace_check", "res",
        EVIDENCE .. "original-residential/sim_d4_mixed.steady.months1-4.txt", RESIDENTIAL_LAST)
      expect(ok, "B0532 residential passes as the original's: " .. tostring(why))
    end
    leave_city()
  end)
end

main(function()
  play("b0530_b0532.steady", nil)
end)
