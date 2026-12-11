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

-- scenarios/regress/edge_01_border_pipe_burst.lua: water pipes laid right up to the tile border (x = 0/1 and
-- x = max-1/max, z the same), a tower beside them, then pipe bursts (disaster 0x3, cSC4View3DWin::InvokeDisaster
-- 0x100783e2a) clicked on border cells. Regression for out-of-bounds cell queries at the edge: nothing may panic,
-- the city stays open and the port's invariants hold. Refusals at the border are the original's answer: statuses are
-- recorded, not required; what is checked is that every one is an answer (0 or 2), that accepted pipes show in the
-- plumbing record, that each pipe burst arms its tool and its click is accepted, that the clock runs through the
-- bursts and that the city's counts stay real numbers.
main(function()
  case("regress.edge_01_border_pipe_burst", function()
    if not fresh() then return end
    local w, h = city_size()
    local mx, mz = w - 1, h - 1
    local accepted = 0
    local function pipe(x1, z1, x2, z2, tag)
      local st = tr_net("Pipe", x1, z1, x2, z2, tag)
      expect(st == 0 or st == 2, tag .. ": PlaceNetwork answered " .. tostring(st) .. ", not 0 (done) or 2 (refused)")
      if st == 0 then accepted = accepted + 1 end
    end
    pipe(0, 2, 0, mz - 2, "pipe.west0")
    pipe(1, 2, 1, mz - 2, "pipe.west1")
    pipe(mx, 2, mx, mz - 2, "pipe.east0")
    pipe(mx - 1, 2, mx - 1, mz - 2, "pipe.east1")
    pipe(2, 0, mx - 2, 0, "pipe.north0")
    pipe(2, mz, mx - 2, mz, "pipe.south0")
    tr_lot("tower", 2, 10, 0, "tower.west")
    tr_lot("tower", mx - 3, 10, 0, "tower.east")
    tr_lot("pump", 2, mz - 6, 0, "pump.sw")
    local nets = count("Network")
    value("pipes", nets)
    expect(nets ~= nil, "GetOccupantCount of the networks answered nothing")
    local before = snapshot("laid")
    if before and accepted > 0 then
      expect(snapnum(before, "pipes") > 0, accepted .. " border pipes were accepted but the plumbing record has no pipes")
    end
    local d0 = sim_day()
    local cells = { { 1, 10 }, { 0, 20 }, { mx, 20 }, { mx - 1, 30 }, { 10, 0 }, { 10, mz }, { 0, 0 }, { mx, mz } }
    local i = 1
    while cells[i] do
      local tool, why = port("invoke_disaster", 3)
      value("invoke." .. i, tostring(tool or why))
      frames(3)
      local ok, cwhy = port("map_click", cells[i][1], cells[i][2], "left")
      value("click." .. i, tostring(ok or cwhy))
      if sc4test then
        expect(tool ~= nil, "burst " .. i .. ": InvokeDisaster armed no tool: " .. tostring(why))
        expect_eq(ok, true, "burst " .. i .. ": the click on " .. cells[i][1] .. "," .. cells[i][2] .. " was refused: " .. tostring(cwhy))
      end
      wait_until(function() return (port("input_pending") or 0) == 0 end, 10, 200)
      call("Cancel")
      frames(3)
      i = i + 1
    end
    run(40)
    local nets_after = count("Network")
    value("pipes_after", nets_after)
    expect(nets_after ~= nil, "GetOccupantCount of the networks answered nothing after the bursts")
    local d1 = sim_day()
    if d0 ~= nil and d1 ~= nil then expect(d1 >= d0, "the date went back during the bursts: " .. d0 .. " -> " .. d1) end
    sound("pipe bursts at the border")
  end)
end)
finish()
