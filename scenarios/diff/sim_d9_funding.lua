-- scenarios/diff/sim_d9_funding.lua: fire department funding.
-- One fire station on the east road of the sim_d4_health town, its department funded at 100, 50, 25
-- or 0 percent from the first day. In the original the station's efficiency is the station's
-- funding mapped through a response curve, the fire protection simulator keeps a funding percentage
-- per station, and it re-evaluates a striking state for every station at each monthly step. How the
-- department's funding changes upkeep and protection is recorded, not asserted. The monthly expense,
-- funds, the department's ideal funding and expenses, EQ and land value are compared every month, and
-- the funding is changed again in month 5 in the last case (100 down to 0) to see the effect of a
-- change in the middle of a run.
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
  "sim_d9_funding.full",
  "sim_d9_funding.half",
  "sim_d9_funding.quarter",
  "sim_d9_funding.zero",
  "sim_d9_funding.cut_later",
})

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

-- The departments whose ideal funding or expenses grew between two tables: the fire department
-- once a station was placed (no other service building is placed).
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

-- The values compared every month, plus the dump's department lines of the departments in `keys`.
local function month_values(tag, keys)
  local s = snapshot(tag)
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  local t = dept_table()
  local i = 1
  while keys and keys[i] do
    local d = t[keys[i]] or { 0, 0 }
    value(tag .. ".dept." .. keys[i], d[1] .. " " .. d[2])
    i = i + 1
  end
  return s
end

-- Plan: coal plant (7..10 x 2..5), road x = 11, residential zone 12..15 and industrial zone 7..10
-- (z 6..40), a second road x = 21 so the fire stations on x 16..20 (left free of zones) have street
-- frontage. Returns the department table taken before any station is placed. `r` and `i` are the
-- zone density codes (1..3 residential, 7..9 industrial), nil to leave that zone out.
local function build_town(r, i)
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  if r then step_zone(r, 12, 6, 15, 40, "zoneR") end
  if i then step_zone(i, 7, 6, 10, 40, "zoneI") end
  return dept_table()
end

-- Places a fire station against the east road at row z; returns the new department keys.
local function place_station(z, before, tag)
  local lot = lot_named(PLAY.LOTS["fire"])
  local x = 21 - lot.w
  step_lot("fire", x, z, 0, tag)
  local keys = grown(before, dept_table())
  value(tag .. ".departments", table.getn(keys))
  return keys
end

local function run_months(first, last, keys)
  local k = first
  while k <= last do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    month_values(string.format("m%02d", k), keys)
    k = k + 1
  end
  return true
end


local function play(name, fraction, later, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town(1, 8)
    local keys = place_station(20, before, "station")
    set_funding_of(keys, fraction, "funding")
    month_values("m00", keys)
    if later then
      if not run_months(1, 4, keys) then return end
      set_funding_of(keys, later, "funding2")
      run_months(5, months, keys)
    else
      run_months(1, months, keys)
    end
    leave_city()
  end)
end

main(function()
  play("sim_d9_funding.full", 1, nil, 8)
  play("sim_d9_funding.half", 0.5, nil, 8)
  play("sim_d9_funding.quarter", 0.25, nil, 8)
  play("sim_d9_funding.zero", 0, nil, 8)
  play("sim_d9_funding.cut_later", 1, 0, 9)
end)
