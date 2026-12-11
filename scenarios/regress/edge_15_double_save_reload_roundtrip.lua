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

-- scenarios/regress/edge_15_double_save_reload_roundtrip.lua: build -> simulate -> save -> quit -> load -> build more and
-- change the taxes -> simulate -> save -> quit -> load. After each load the city must read back exactly as saved: the
-- same date, the same building/network/power occupant counts and the same tax rates. The port also checks
-- save -> reload -> same dump (prelude expect_save_reload_same) after the second load.
local TAXES = { 0, 3, 6, 9, 11 }

local function state(tag)
  local s = { date = sim_day(), b = count("Building"), n = count("Network"), p = count({ "PowerPole", "PowerLine" }) }
  local i = 1
  s.tax = ""
  while TAXES[i] do s.tax = s.tax .. tostring(port("tax", TAXES[i])) .. "," i = i + 1 end
  value(tag .. ".date", tostring(s.date))
  value(tag .. ".buildings", tostring(s.b))
  value(tag .. ".network", tostring(s.n))
  value(tag .. ".power", tostring(s.p))
  value(tag .. ".tax", s.tax)
  return s
end

local function same(a, b, tag)
  expect_eq(b.date, a.date, tag .. ": date")
  expect_eq(b.b, a.b, tag .. ": buildings")
  expect_eq(b.n, a.n, tag .. ": network pieces")
  expect_eq(b.p, a.p, tag .. ": power pieces")
  expect_eq(b.tax, a.tax, tag .. ": tax rates")
end

-- Save, quit to the region, load the city again, paused.
local function roundtrip(name)
  call("SaveCity")
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  frames(5)
  return true
end

main(function()
  case("regress.edge_15_double_save_reload_roundtrip", function()
    if not fresh() then return end
    town()
    value("grow1", tostring(advance_month()))
    local _, name = call("GetCityName")
    name = name or "Playville"
    local s1 = state("saved1")
    if not roundtrip(name) then return end
    local r1 = state("loaded1")
    same(s1, r1, "first reload")
    -- More building and different taxes.
    step_net("Road", 20, 6, 20, 40, "road2")
    step_zone(4, 21, 6, 24, 40, "zoneC")
    step_zone(2, 12, 6, 15, 14, "upzone")
    step_taxes({ all = 7 }, "taxes7")
    value("grow2", tostring(advance_month()))
    local s2 = state("saved2")
    if not roundtrip(name) then return end
    local r2 = state("loaded2")
    same(s2, r2, "second reload")
    expect(s2.b >= 0 and r2.tax ~= r1.tax or not port_has("tax"), "the second reload kept the old tax rates")
    expect_save_reload_same()
    sound("double round trip")
  end)
end)
finish()
