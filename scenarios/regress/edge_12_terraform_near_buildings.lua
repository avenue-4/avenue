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

-- scenarios/regress/edge_12_terraform_near_buildings.lua: the mayor-mode landscape brushes (raise, lower, level:
-- TERR.mayor_brush, the player's own input by window id) dragged over cells right beside roads and zoned/built lots,
-- the simulation run between them. The terrain altitude under the brush must change in the brush's direction without a
-- crash, the buildings and roads beside it survive (counts recorded) and the invariants hold. Needs the UI crawler's
-- input (sc4test.click_item); a binary without it skips the case.
use("ui")
use("ui_routes")
use("terrain")

main(function()
  case("regress.edge_12_terraform_near_buildings", function()
    if not port_has("click_item") or not port_has("altitude") then return skip("no UI input (sc4test.click_item/altitude)") end
    if not fresh() then return end
    town()
    value("grow", tostring(advance_month()))
    local b0 = count("Building", 7, 6, 15, 40)
    local n0 = count("Network", 11, 6, 11, 40)
    local plan = { { "raise", 17, 20, 20, 24 }, { "lower", 5, 20, 6, 24 }, { "level", 16, 28, 20, 32 },
                   { "raise", 12, 41, 14, 44 }, { "lower", 12, 3, 14, 5 } }
    local i = 1
    while plan[i] do
      local p = plan[i]
      local a0 = port("altitude", p[2] + 1, p[3] + 1)
      TERR.mayor_brush(p[1], p[2], p[3], p[4], p[5], 12)
      local a1 = port("altitude", p[2] + 1, p[3] + 1)
      value("alt." .. i .. "." .. p[1], tostring(a0) .. " -> " .. tostring(a1))
      if type(a0) == "number" and type(a1) == "number" then
        expect(finite(a1), "altitude not finite after " .. p[1])
        if p[1] == "raise" then expect(a1 >= a0, "raise lowered the terrain " .. a0 .. " -> " .. a1) end
        if p[1] == "lower" then expect(a1 <= a0, "lower raised the terrain " .. a0 .. " -> " .. a1) end
      end
      run(15)
      i = i + 1
    end
    value("buildings", tostring(b0) .. " -> " .. tostring(count("Building", 7, 6, 15, 40)))
    value("road", tostring(n0) .. " -> " .. tostring(count("Network", 11, 6, 11, 40)))
    sound("terraform beside buildings")
  end)
end)
finish()
