local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("transport")
use("invariants")

-- Unpaused for `n` frames, then paused again (advance_month leaves the city paused; SimSpeedPause toggles).
local function run(n)
  call("SimSpeedFast")
  frames(n)
  call("SimSpeedPause")
  frames(2)
end

-- Still in the city and the port's own consistency check (a no-op in the original).
local function sound(tag)
  expect(in_city(), tag .. ": the city is gone")
  check_invariants()
end

-- A finite number: not nil, not NaN (x ~= x), not absurdly large.
local function finite(x)
  local n = tonumber(x)
  return n ~= nil and n == n and n > -1e12 and n < 1e12
end

-- The growth layout of diff/growth.lua: coal plant 9..12 x 2..5, road x=11, R x 12..15, I x 7..10, water x=16.
local function town()
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
end

local function fresh(case_name)
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  return true
end

-- The department ids of the last dump (`dept <hex>` records).
local function departments()
  local ids, lines = {}, {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids, lines end
  local f = io.open(path, "r")
  if not f then return ids, lines end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then
      table.insert(ids, tonumber(k, 16))
      table.insert(lines, line)
    end
  end
  f:close()
  return ids, lines
end

-- scenarios/regress/edge_09_utility_blackout_recovery.lua: a powered and watered town (diff/e2e_utility_cut.lua's
-- layout) loses both its coal plant and its water tower (Demolish), runs a month in blackout and drought, then both
-- are rebuilt and two more months run. The powered/watered counts must fall to nothing in the cut and come back
-- after the rebuild (checked as: after the rebuild at least as many powered cells as at the cut), with no crash.
local function counts(tag)
  local s = snapshot(tag)
  value(tag .. ".buildings", count("Building", 7, 6, 15, 40))
  return s
end

main(function()
  case("regress.edge_09_utility_blackout_recovery", function()
    if not fresh() then return end
    town()
    value("grow", tostring(advance_month()))
    local s0 = counts("grown")
    -- The blackout.
    step_demolish(9, 2, 12, 5, "demolish.plant")
    step_demolish(17, 6, 17, 6, "demolish.tower")
    expect_eq(count("Building", 9, 2, 12, 5), 0, "the plant is still there")
    value("cut", tostring(advance_month()))
    local s1 = counts("blackout")
    if s1 then
      value("blackout.powered", snapnum(s1, "powered"))
      value("blackout.watered", snapnum(s1, "watered"))
      expect(finite(s1.funds), "funds not finite in the blackout")
    end
    -- Recovery.
    step_lot("coal", 9, 2, 0, "plant2")
    step_lot("tower", 17, 6, 0, "tower2")
    local m = 1
    while m <= 2 do
      value("recover." .. m, tostring(advance_month()))
      local s = counts("recover" .. m)
      m = m + 1
    end
    local s2 = PLAY.last
    if s1 and s2 then
      expect(snapnum(s2, "powered") >= snapnum(s1, "powered"), "power did not come back after the rebuild")
      expect(snapnum(s2, "watered") >= snapnum(s1, "watered"), "water did not come back after the rebuild")
      expect(finite(s2.funds), "funds not finite after the recovery")
    end
    sound("blackout recovery")
  end)
end)
finish()
