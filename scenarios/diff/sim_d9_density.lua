-- scenarios/diff/sim_d9_density.lua: flammability by zone density, and fire coverage over it.
-- The same coal plant and road with different zones: low-density residential only, high-density
-- residential only, light industry only and heavy industry only, each grown for 8 game months with
-- no fire station. In the original the flammability simulator rates each building occupant from its
-- exemplar's flammability property times a factor (state-dependent for buildings, 1 for one other
-- occupant type), clamps it to 0..255, sums it per tract and keeps an average and a hotspot list.
-- Which zone ends up more flammable is not asserted here: the cases record the average. Nothing
-- here starts a fire (random fire starts depend on the dice); the compared values are the grown
-- town, its funds, EQ, land value and the monthly income and expense, and the fire departments'
-- lines. The last case adds a station beside the high-density zone to see its effect over the
-- same grid.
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
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({
  "sim_d9_density.res_low",
  "sim_d9_density.res_high",
  "sim_d9_density.ind_light",
  "sim_d9_density.ind_heavy",
  "sim_d9_density.res_high_station",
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


local function play(name, r, i, station, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town(r, i)
    local keys = {}
    if station then keys = place_station(20, before, "station") end
    month_values("m00", keys)
    run_months(1, months, keys)
    leave_city()
  end)
end

main(function()
  play("sim_d9_density.res_low", 1, nil, false, 8)
  play("sim_d9_density.res_high", 3, nil, false, 8)
  play("sim_d9_density.ind_light", nil, 7, false, 8)
  play("sim_d9_density.ind_heavy", nil, 9, false, 8)
  play("sim_d9_density.res_high_station", 3, nil, true, 8)
end)
