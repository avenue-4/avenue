-- scenarios/diff/rosetta2_diagonal_network_costs.lua: the same network kind dragged straight and on the diagonal over
--   the same span, so the network tool's cost, the cells it lays and the monthly upkeep of a diagonal piece are
--   compared with a straight one of the same length.
--   road_and_street: a straight road 6,6-6,26 and a diagonal road 10,6-30,26, a straight street 36,6-36,26 and a
--     diagonal street 40,6-60,26; two months;
--   avenue_and_rail: the same four spans with avenue and rail; two months;
--   shallow_slopes: roads dragged at 2:1 (10,6-30,16) and 1:2 (36,6-46,26), which the tool must turn into a mix of
--     straight and diagonal pieces, beside a straight 21-cell road 6,6-6,26 for scale; two months.
--   Every drag records its PlaceNetwork answer and cost, the funds before and after (paused) and the network
--   occupants in its box; each month records the snapshot (network counts by type, money, the transport grids) and
--   the funds.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_diagonal_network_costs.lua
-- sc4test: timeout 600
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- PlaceNetwork whose answer is only recorded (a refusal is the original's answer, compared like any value), with
-- the funds it took while paused and the network occupants of its box.
local function try_net(kind, x1, z1, x2, z2, tag)
  guard()
  local f0 = play_funds()
  local st, cost = call("PlaceNetwork", NET_NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local f1 = play_funds()
  value(tag, tostring(st) .. " " .. tostring(cost) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f0 - f1) end
  value(tag .. ".occupants", count("Network", math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st == 0
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".network", count("Network", 0, 0, 63, 63))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "month_expense") >= 0, tag .. ": negative month expense")
  end
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  return true
end

-- A straight and a diagonal drag of `kind`, 21 cells each; the case expects at least one of them laid.
local function pair(kind, xs, xd, tag)
  local a = try_net(kind, xs, 6, xs, 26, tag .. ".straight")
  local b = try_net(kind, xd, 6, xd + 20, 26, tag .. ".diagonal")
  expect(a or b, "neither " .. kind .. " drag was laid")
end

main(function()
  case("rosetta2_diagonal_network_costs.road_and_street", function()
    if not fresh() then return end
    pair("Road", 6, 10, "road")
    pair("Street", 36, 40, "street")
    look("m0")
    if run_months(1, 2) then leave_city() end
  end)

  case("rosetta2_diagonal_network_costs.avenue_and_rail", function()
    if not fresh() then return end
    pair("Avenue", 6, 10, "avenue")
    pair("Rail", 36, 40, "rail")
    look("m0")
    if run_months(1, 2) then leave_city() end
  end)

  case("rosetta2_diagonal_network_costs.shallow_slopes", function()
    if not fresh() then return end
    local a = try_net("Road", 6, 6, 6, 26, "road.straight")
    try_net("Road", 10, 6, 30, 16, "road.slope_2_1")
    try_net("Road", 36, 6, 46, 26, "road.slope_1_2")
    expect(a, "the straight road was not laid")
    look("m0")
    if run_months(1, 2) then leave_city() end
  end)
end)
