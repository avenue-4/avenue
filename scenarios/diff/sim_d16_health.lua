-- scenarios/diff/sim_d16_health.lua: the effect of health buildings on residents over months.
-- The original's residential simulator keeps a health quality grid (HQ) that every funded clinic or
-- hospital raises around it in proportion to its funding, and life expectancy follows HQ and
-- education; an unfunded building does not contribute and can go on strike. These cases place the
-- health building beside the east road of the sim_d4 town (the zone strip is left alone) and compare
-- HQ, life expectancy, population, land value and money every month.
--   baseline     no health building at all.
--   clinic_100   an urgent care clinic with its department fully funded.
--   hospital_100 a medical center fully funded.
--   hospital_0   the same medical center with its department cut to zero.
-- The department is found as the one whose ideal funding grew when the building was placed.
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
  "sim_d16_health.baseline",
  "sim_d16_health.clinic_100",
  "sim_d16_health.hospital_0",
  "sim_d16_health.hospital_100",
})

local COAL = tonumber("02000002", 16)

-- The values compared every month: residents, the three residential demands, quality grids, money.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dR2", snapnum(s, "dR2"))
  value(tag .. ".dR3", snapnum(s, "dR3"))
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  return s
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

local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(2, 12, 6, 15, 40, "zoneR")
  return dept_table()
end

local function play(name, role, funding, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = build_town()
    if role then
      local lot = lot_named(PLAY.LOTS[role] or role)
      step_lot(role, 21 - lot.w, 20, 0, role)
      local keys = grown(before, dept_table())
      value("departments", table.getn(keys))
      local i = 1
      while keys[i] do
        local ok = port("set_funding", tonumber(keys[i], 16), funding)
        value("funding." .. keys[i], tostring(ok) .. " " .. tostring(funding))
        i = i + 1
      end
    end
    month_values("m00")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  play("sim_d16_health.baseline", nil, 1, 10)
  play("sim_d16_health.clinic_100", "clinic", 1, 10)
  play("sim_d16_health.hospital_100", "hospital", 1, 10)
  play("sim_d16_health.hospital_0", "hospital", 0, 8)
end)
