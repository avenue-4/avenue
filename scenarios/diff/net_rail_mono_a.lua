-- scenarios/diff/net_rail_mono_a.lua: rail-type transit, one hypothesis per case, two months each.
--   Rail (passenger and grand stations), light rail, monorail and subway lines with their stations, a rail
--   line crossing the town road (a level crossing), and the same stations with every department's funding
--   at 0% (the transit upkeep is cut). Each case records funds, the sum of the departments' ideal funding and
--   expenses, the buildings on the transit sites, population and demand every month.
-- Run: tools/sc4diff.py scenarios/diff/net_rail_mono_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "net_rail_mono_a.rail_crossing", "net_rail_mono_a.rail_station", "net_rail_mono_a.grand_station", "net_rail_mono_a.lightrail", "net_rail_mono_a.monorail", "net_rail_mono_a.subway", "net_rail_mono_a.rail_funding_0", "net_rail_mono_a.subway_funding_0", "net_rail_mono_a.monorail_funding_0" })

-- Every department of the budget (the funding sliders), as the dump lists them.
local DEPTS = { "09188f42", "09188f4c", "28f55a9f", "2a5a723f", "4a4155ab", "4a538cc6", "6a4119f0",
  "6a42a8f5", "8910bc8a", "8a416368", "8a4260a6", "a2963983", "a2963984", "aa4014b4", "aa538cb3",
  "c921ceea", "c921ceeb", "ea59717a" }

local function dept_ids()
  local ids = {}
  local i = 1
  while DEPTS[i] do
    ids[i] = tonumber(DEPTS[i], 16)
    i = i + 1
  end
  return ids
end

-- The base town: coal plant, a road south from z = 16 at x = 11 with a branch along z = 48, R and I zones,
-- a water tower with its pipe.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 12, 48, 30, 48, "branch")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- A raw drag: the status and the funds taken are values; a refusal is not a failure.
local function net(kind, x1, z1, x2, z2, tag)
  local before = play_funds()
  local st = call("PlaceNetwork", kind == "Monorail" and 9 or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value("net." .. tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value("net." .. tag .. ".cost", before - after) end
  value("net." .. tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
end

local function dept_sums()
  local ideal, exp = 0, 0
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ideal, exp end
  local f = io.open(path, "r")
  if not f then return ideal, exp end
  for line in f:lines() do
    local _, _, k, i, e = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then
      ideal = ideal + (tonumber(i) or 0)
      exp = exp + (tonumber(e) or 0)
    end
  end
  f:close()
  return ideal, exp
end

local function sample(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i, e = dept_sums()
  value(tag .. ".dept.ideal", i)
  value(tag .. ".dept.expenses", e)
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.transit", count("Building", 5, 40, 30, 62))
  return s
end

local function run_months(months)
  sample("m0")
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    sample("m" .. k)
    k = k + 1
  end
  leave_city()
  return true
end

main(function()
  case("net_rail_mono_a.rail_crossing", function()
    if not town() then return end
    net("Rail", 5, 45, 30, 45, "rail.cross")
    run_months(2)
  end)
  case("net_rail_mono_a.rail_station", function()
    if not town() then return end
    net("Rail", 12, 56, 30, 56, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_lot("rail_station", 16, 53, 0, "station")
    run_months(2)
  end)
  case("net_rail_mono_a.grand_station", function()
    if not town() then return end
    net("Rail", 12, 56, 30, 56, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_lot("GrandRailStation", 16, 57, 0, "grand")
    run_months(2)
  end)
  case("net_rail_mono_a.lightrail", function()
    if not town() then return end
    net("LightRail", 12, 47, 28, 47, "lr")
    step_lot("LightRailStation", 14, 46, 0, "lr1")
    step_lot("LightRailStation", 24, 46, 0, "lr2")
    run_months(2)
  end)
  case("net_rail_mono_a.monorail", function()
    if not town() then return end
    net("Monorail", 12, 47, 28, 47, "mono")
    step_lot("MonorailStation", 14, 46, 0, "mono1")
    step_lot("MonorailStation", 24, 46, 0, "mono2")
    run_months(2)
  end)
  case("net_rail_mono_a.subway", function()
    if not town() then return end
    step_net("Subway", 12, 47, 28, 47, "subway")
    step_lot("subway_station", 12, 47, 0, "st1")
    step_lot("subway_station", 28, 47, 0, "st2")
    run_months(2)
  end)
  case("net_rail_mono_a.rail_funding_0", function()
    if not town() then return end
    net("Rail", 12, 56, 30, 56, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_lot("rail_station", 16, 53, 0, "station")
    step_funding(dept_ids(), 0, "zero")
    run_months(2)
  end)
  case("net_rail_mono_a.subway_funding_0", function()
    if not town() then return end
    step_net("Subway", 12, 47, 28, 47, "subway")
    step_lot("subway_station", 12, 47, 0, "st1")
    step_lot("subway_station", 28, 47, 0, "st2")
    step_funding(dept_ids(), 0, "zero")
    run_months(2)
  end)
  case("net_rail_mono_a.monorail_funding_0", function()
    if not town() then return end
    net("Monorail", 12, 47, 28, 47, "mono")
    step_lot("MonorailStation", 14, 46, 0, "mono1")
    step_lot("MonorailStation", 24, 46, 0, "mono2")
    step_funding(dept_ids(), 0, "zero")
    run_months(2)
  end)
end)
