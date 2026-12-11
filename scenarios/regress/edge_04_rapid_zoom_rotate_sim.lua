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

-- scenarios/regress/edge_04_rapid_zoom_rotate_sim.lua: the simulation runs at Cheetah while the camera cycles every
-- zoom level (Zoom0..Zoom5, then ZoomIn/ZoomOut) and all four rotations (RotateCW x4, RotateCCW x4), back and forth,
-- re-targeting the view each time. The date must never go back and the city must stay open; four CW turns are one
-- full circle, so the view target after them is the one before.
main(function()
  case("regress.edge_04_rapid_zoom_rotate_sim", function()
    if not fresh() then return end
    town()
    call("SimSpeedFast")
    local last = sim_day()
    local back, calls, bad = 0, 0, 0
    local function tick(n)
      frames(n)
      local d = sim_day()
      if d and last and d < last then back = back + 1 end
      if d then last = d end
    end
    local function cam(name, ...)
      local st = call(name, unpack(arg))
      calls = calls + 1
      if st ~= nil and st ~= 0 then bad = bad + 1 end
      tick(1)
    end
    local round = 1
    while round <= 3 do
      local z = 0
      while z <= 5 do cam("Zoom" .. z) cam("SetViewTarget", "cell", 8 + z * 8, 8 + round * 10) z = z + 1 end
      z = 5
      while z >= 0 do cam("Zoom" .. z) z = z - 1 end
      local r = 1
      while r <= 4 do cam("RotateCW") r = r + 1 end
      r = 1
      while r <= 4 do cam("RotateCCW") r = r + 1 end
      cam("ZoomIn") cam("ZoomIn") cam("ZoomOut") cam("ZoomOut")
      cam("RotateCW") cam("ZoomIn") cam("RotateCCW") cam("ZoomOut")
      tick(10)
      round = round + 1
    end
    value("camera.calls", calls)
    value("camera.nonzero_status", bad)
    value("date.back", back)
    expect_eq(back, 0, "the date went back")
    call("SimSpeedPause")
    frames(3)
    sound("zoom/rotate while simulating")
  end)
end)
finish()
