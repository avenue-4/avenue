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

-- scenarios/regress/edge_14_speed_switching_monotonic_date.lua: the game speed switched Pause -> Turtle (Slow) ->
-- Rhino (Medium) -> Cheetah (Fast) -> Pause, twice over, every few frames. cSC4Simulator::SimulateTimePassage
-- (0x1001f05d6) only ever adds days, so the date must be strictly non-decreasing across every switch and must stay
-- frozen while paused. (SimSpeedPause toggles, so it is only sent while a speed is running.) frames:<n> per phase.
main(function()
  case("regress.edge_14_speed_switching_monotonic_date", function()
    if not fresh() then return end
    town()
    local per = argnum("frames", 40)
    local last = sim_day()
    if last == nil then return skip("no simulation date") end
    local back, switches, moved = 0, 0, 0
    local function watch(n)
      local i = 0
      while i < n do
        frames(1)
        local d = sim_day()
        if d ~= nil then
          if d < last then back = back + 1 value("back", last .. "->" .. d) end
          last = d
        end
        i = i + 1
      end
    end
    -- play_new_city leaves the city running (as econ_16 relies on): one toggle pauses it, then the date is frozen.
    call("SimSpeedPause")
    frames(2)
    last = sim_day()
    local d0 = last
    watch(per)
    expect_eq(last, d0, "the date moved while paused at the start")
    local round = 1
    while round <= 2 do
      local names = { "SimSpeedSlow", "SimSpeedMedium", "SimSpeedFast" }
      local i = 1
      while names[i] do
        local st = call(names[i])
        switches = switches + 1
        expect(st == 0, names[i] .. " status " .. tostring(st))
        local before = last
        watch(per)
        if last > before then moved = moved + 1 end
        i = i + 1
      end
      -- Rapid alternation: a few frames each, no waiting.
      local j = 1
      while j <= 6 do
        call(names[1 + math.mod(j, 3)])
        switches = switches + 1
        watch(2)
        j = j + 1
      end
      call("SimSpeedPause")
      watch(3)
      local frozen = last
      watch(per)
      expect_eq(last, frozen, "the date moved while paused (round " .. round .. ")")
      round = round + 1
    end
    value("switches", switches)
    value("phases_with_progress", moved)
    value("date.back", back)
    expect_eq(back, 0, "the date went back")
    expect(moved > 0, "the date never advanced at any speed")
    sound("speed switching")
  end)
end)
finish()
