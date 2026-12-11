-- scenarios/regress/sat_10_disaster_fire_dispatch_recovery.lua: the fire torch, the fire engines and the town's state
-- after them.
--   torch_dispatch_town_stands: a small town of libraries and kiosks inside a road ring with a fire station at each
--     end; the fire torch is armed and clicked on the town, the town is watched for three windows, then the fire
--     engines are dispatched with the dispatch tool. Checked: the torch tool is the active tool and its click is
--     accepted; the disaster layer stays enabled with no disaster ongoing; no fire burns and no building is lost; no
--     engine is out before the dispatch and exactly one is out right after it, and it stays out for the next 240
--     frames;
--   station_adds_protection_and_budget: the same coal-and-road town grown for a month with and without a fire
--     station beside the homes: the station raises the fire department's budget lines and the fire protection grid.
-- Behaviour: the torch tool arms and its click is accepted, but the lone torch click of a scenario does not light a
--   fire that the sim keeps burning (a fire needs the clock running over flammable lots), so the town the torch was
--   used on is whole afterwards; the dispatch tool sends one fire engine from the stations to the clicked cell even
--   when nothing burns; a fire station adds to the fire department's ideal funding or expenses and spreads fire
--   protection over the cells around it.
-- Why: the town, the order of the steps and the counts are those of diff/b0537_fire_engines.lua (evidence/original-
--   snapshots/b0537.fire_engines.txt: engines 0 until the dispatch and 1 after it, in every one of the following
--   windows; 10 buildings and no fire throughout), and the torch answers (tool cSC4ViewInputControlTorch, click true,
--   disaster state 0/0/1: none ongoing, no locations, enabled) are those of diff/disaster_a.lua and
--   diff/disaster_c_fire_coverage.lua (evidence/original-snapshots/disaster_a.fire.txt). The fire-station case is the
--   disaster_c town (coal plant, road x = 11, residential 12..15 x 6..40); its station site 16,22 is that case's.
-- Port only (the automata counts, the disaster state, the input probes, the dump and the protection grid are the
--   test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_10
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local TORCH = tonumber("a9de8784", 16) -- the fire item of the disaster menu
local DEPT_FIRE = "28f55a9f"

-- The fire engines out on the streets (the vehicle manager's count), the fires burning and the buildings standing.
local function look(tag)
  local v = port("automata")
  local fires = count("Fire")
  local buildings = count("Building")
  value(tag .. ".engines", tostring(v))
  value(tag .. ".fires", tostring(fires))
  value(tag .. ".buildings", tostring(buildings))
  return v, fires, buildings
end

-- `n` frames at slow speed in windows of 30 frames, each one checked against the expected counts; then paused.
local function watch(first, last, tag, engines, standing)
  call("SimSpeedSlow")
  local k = first
  while k <= last do
    frames(30)
    local v, fires, buildings = look(tag .. k)
    expect_eq(v, engines, "fire engines out in window " .. tag .. k)
    expect_eq(fires, 0, "fires burning in window " .. tag .. k)
    expect_eq(buildings, standing, "buildings standing in window " .. tag .. k)
    k = k + 1
  end
  call("SimSpeedPause")
  frames(3)
end

-- The fire department's { ideal, expenses } from a dump; nil when there is no dump. A department with no record yet
-- (nothing of its kind built) reads { 0, 0 }; `must_exist` makes a missing record a failure.
local function fire_dept(must_exist)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    fail_at(2, "no dump to read the fire department from")
    return nil
  end
  local f = io.open(path, "r")
  if not f then
    fail_at(2, "the dump " .. path .. " cannot be read")
    return nil
  end
  local res = { 0, 0 }
  local found = false
  for line in f:lines() do
    local _, _, ideal, exp = string.find(line, "^dept " .. DEPT_FIRE .. " .-ideal=(%S+) expenses=(%S+)")
    if ideal then
      res = { tonumber(ideal) or 0, tonumber(exp) or 0 }
      found = true
    end
  end
  f:close()
  if must_exist and not found then fail_at(2, "the dump has no fire department record") end
  return res
end

main(function()
  case("regress.sat_10_disaster_fire_dispatch_recovery.torch_dispatch_town_stands", function()
    if not port_has("automata") or not port_has("invoke_disaster") or not port_has("map_click") then
      return skip("port only: the automata counts and the input probes are the test kernel's")
    end
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    -- A road ring round the block (x 18..46, z 22..42) and a road through its middle row.
    step_net("Road", 18, 22, 46, 22, "road.n")
    step_net("Road", 18, 42, 46, 42, "road.s")
    step_net("Road", 18, 22, 18, 42, "road.w")
    step_net("Road", 46, 22, 46, 42, "road.e")
    step_net("Road", 18, 32, 46, 32, "road.mid")
    -- The town: libraries and kiosks between the ring and the middle road.
    local k = 0
    local i = 0
    while i <= 3 do
      local j = 0
      while j <= 1 do
        k = k + 1
        local x, z = 24 + i * 4, 28 + j * 5
        if math.mod(k, 2) == 0 then
          step_lot("CV1x1_PoliceKiosk", x, z, 0, "town" .. k)
        else
          step_lot("CV2x2_SmallLibrary", x, z, 0, "town" .. k)
        end
        j = j + 1
      end
      i = i + 1
    end
    step_lot("fire", 19, 24, 0, "station_w")
    step_lot("fire", 43, 24, 0, "station_e")
    frames(10)
    local v0, fires0, buildings0 = look("t0")
    expect_eq(v0, 0, "fire engines out before anything happened")
    expect_eq(fires0, 0, "fires burning before the torch")
    expect_eq(buildings0, 10, "buildings of the town: 8 lots and 2 fire stations")
    local on, locs, en = port("disaster_state")
    expect_eq(tostring(on) .. "/" .. tostring(locs) .. "/" .. tostring(en), "0/0/1", "disaster state before the torch")

    -- The torch, armed with the clock running and clicked on the town.
    call("SetViewTarget", "cell", 32, 28)
    frames(30)
    call("SimSpeedSlow")
    local tool, why = port("invoke_disaster", TORCH)
    expect_eq(tool, "cSC4ViewInputControlTorch", "the tool the torch menu item armed: " .. tostring(why))
    frames(5)
    local ok, cwhy = port("map_click", 32, 28, "left")
    expect_eq(ok, true, "the torch click on the town was refused: " .. tostring(cwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    frames(30)
    call("Cancel")
    call("SimSpeedPause")
    frames(2)
    on, locs, en = port("disaster_state")
    expect_eq(tostring(on) .. "/" .. tostring(locs) .. "/" .. tostring(en), "0/0/1", "disaster state after the torch click")
    watch(1, 3, "burn", 0, 10)

    -- The fire engines are dispatched to the town's centre.
    expect_eq(call("DispatchFireTool"), 0, "DispatchFireTool")
    frames(2)
    local dok, dwhy = port("map_click", 32, 28, "left")
    expect_eq(dok, true, "the dispatch click was refused: " .. tostring(dwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    call("Cancel")
    frames(2)
    local v1, fires1, buildings1 = look("dispatched")
    expect_eq(v1, 1, "fire engines out right after the dispatch")
    expect_eq(fires1, 0, "fires burning after the dispatch")
    expect_eq(buildings1, 10, "buildings standing after the dispatch")
    watch(1, 8, "after", 1, 10)
    leave_city()
  end)

  case("regress.sat_10_disaster_fire_dispatch_recovery.station_adds_protection_and_budget", function()
    if not port_has("grid_stat") or not port_has("dump") then
      return skip("port only: the protection grid and the dump are the test kernel's")
    end
    -- The same town twice: without and with a fire station beside the homes (the disaster_c town).
    local protection = {}
    local variant = 1
    while variant <= 2 do
      if not play_new_city("Timbuktu", "small") then return end
      PLAY.speed = argval("speed", "fast")
      step_lot("coal", 7, 2, 0, "plant")
      step_net("Road", 11, 6, 11, 40, "road")
      step_zone(1, 12, 6, 15, 40, "zoneR")
      step_zone(4, 7, 6, 10, 22, "zoneC")
      step_zone(8, 7, 24, 10, 40, "zoneI")
      local before = fire_dept()
      if variant == 2 then
        step_lot("fire", 16, 22, 0, "station")
        local after = fire_dept(true)
        if before and after then
          expect(after[1] > before[1] or after[2] > before[2],
            "the fire station changed neither the ideal funding (" .. before[1] .. " -> " .. after[1] .. ") nor the expenses ("
            .. before[2] .. " -> " .. after[2] .. ")")
          expect(after[1] >= before[1] and after[2] >= before[2], "the fire station lowered a budget line of the fire department")
        end
        expect_eq(count("Building", 16, 22, 17, 23), 1, "buildings on the station lot")
      end
      frames(10)
      if not advance_month() then return fail_at(1, "the date did not move in the first month") end
      local max, mx, mz, avg = port("grid_stat", "fire", 8, 12, 24, 32)
      value("protection." .. variant, tostring(max) .. " " .. tostring(avg))
      if not expect(type(max) == "number", "no fire protection reading in variant " .. variant .. ": " .. tostring(mx)) then
        return
      end
      protection[variant] = { max = max, avg = avg }
      leave_city()
      variant = variant + 1
    end
    expect(protection[2].max > protection[1].max,
      "the station raised no fire protection: best " .. protection[1].max .. " without, " .. protection[2].max .. " with")
    expect(protection[2].avg > protection[1].avg,
      "the station raised no average fire protection: " .. protection[1].avg .. " without, " .. protection[2].avg .. " with")
  end)
end)
