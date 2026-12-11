-- scenarios/diff/hunt_hard_disaster_fire.lua: one fire lit with the torch in a dense block of
-- libraries, followed until it is out, without and with a fire station covering the block.
--   The fire manager updates each burning occupant on its own random generator. Every update:
--   the block's average fire-protection coverage goes through the manager's protection curve and
--   is rounded; when that value is above zero the fire's counter drops by a uniform draw in
--   [0, value], otherwise it rises by one. The counter picks the burn stage from the stage
--   thresholds; reaching the occupant's highest stage burns it down, and the two stages below it
--   mark the lot as burning or burnt. Then one more uniform draw against the stage's spread chance
--   decides whether a neighbouring cell catches, chosen by two Gaussian draws (x, then z); lighting
--   that cell draws again (the chance roll and the fire's family). So the buildings left, the
--   rubble and the day the last fire dies replay the whole draw sequence: one extra or missing
--   draw changes which cells catch.
--   Automata stay paused in deterministic runs on both binaries, so no fire engine reaches the
--   block: the hose term is always zero and only the coverage term acts.
-- Cases (the first is the clean one: later cases start from a different random state):
--   nostation: no coverage, so the counter only rises; the fire spreads through the block until
--     every lit building burns down.
--   station: a two-engine station west of the block, two months for its coverage to build up,
--     then the same fire; the coverage draw pulls the counter down, so the fire should die early.
-- Values: the occupant counts before, right after the click and when the fires are out, the days
-- until the last fire died (a day cap ends the wait), the disaster layer, and a full snapshot.
-- Run: tools/sc4diff.py scenarios/diff/hunt_hard_disaster_fire.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "hunt_hard_disaster_fire.nostation",
  "hunt_hard_disaster_fire.station",
})

local CX, CZ = 32, 32 -- the block's centre cell (small city: 64x64)
local BX1, BZ1, BX2, BZ2 = CX - 4, CZ - 4, CX + 3, CZ + 3 -- the block: 4x4 libraries of 2x2 cells
local TORCH = "a9de8784" -- the god tab's fire item, as InvokeDisaster takes it

local function place(name, x1, z1, tag)
  local l = lot_named(name)
  if not l then
    value(tag, "no-catalog-lot")
    return
  end
  value(tag, tostring(call("PlaceLot", l.id, x1 + math.floor(l.w / 2), z1 + math.floor(l.d / 2), 0, false, false)))
end

--- The block: sixteen 2x2 libraries side by side, so a spread cell next to a burning one almost
--- always holds a building; a wind plant west of it, away from the block.
local function town(with_station)
  local k = 0
  for i = 0, 3 do
    for j = 0, 3 do
      k = k + 1
      place("CV2x2_SmallLibrary", BX1 + i * 2, BZ1 + j * 2, "place" .. k)
    end
  end
  place("Up2x1_WindPower", CX - 9, CZ + 1, "place_wind")
  if with_station then place("CV1x2_2engineStationHouse", CX - 9, CZ - 2, "place_station") end
end

local function counts(t)
  value(t .. ".fires", count("Fire") or "nil")
  value(t .. ".buildings", count("Building") or "nil")
  value(t .. ".block", count("Building", BX1, BZ1, BX2, BZ2) or "nil")
  value(t .. ".funds", play_funds())
  if port_has("disaster_state") then
    local on, locs, en = port("disaster_state")
    value(t .. ".ds", tostring(on) .. "/" .. tostring(locs) .. "/" .. tostring(en))
  end
end

--- Runs at fast speed until no fire is left or `cap` days passed; paused at the end. Records the
--- days it took (the cap when the fires outlived it).
local function until_out(cap)
  local d0 = sim_day()
  if d0 == nil then
    value("date_unavailable", 1)
    return false
  end
  call("SimSpeedFast")
  local n, out = 0, nil
  local limit = argnum("fire_frames", 30000)
  while n < limit do
    frames(2)
    n = n + 2
    local d = sim_day()
    if (count("Fire") or 1) == 0 then
      out = (d or d0) - d0
      break
    end
    if d ~= nil and d >= d0 + cap then break end
  end
  call("SimSpeedPause")
  value("out.days", out or ("cap" .. cap))
  return out ~= nil
end

local function fire_case(name, with_station)
  case("hunt_hard_disaster_fire." .. name, function()
    if not play_new_city("Timbuktu", "small") then return end
    town(with_station)
    frames(10)
    counts("placed")
    -- Two months so the protection simulator has spread the station's coverage (both cases run
    -- them, so the cases differ only by the station).
    local k = 1
    while k <= 2 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        return
      end
      k = k + 1
    end
    snapshot("pre")
    counts("pre")
    call("SetViewTarget", "cell", CX, CZ)
    frames(30)
    local tool, why = port("invoke_disaster", tonumber(TORCH, 16))
    value("tool", tostring(tool or why))
    frames(5)
    local ok, cwhy = port("map_click", CX, CZ, "left")
    value("click", tostring(ok or cwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    call("Cancel")
    frames(2)
    counts("lit")
    until_out(60)
    counts("out")
    snapshot("out")
    if advance_month() then
      snapshot("m1")
      counts("m1")
    end
    leave_city()
  end)
end

main(function()
  fire_case("nostation", false)
  fire_case("station", true)
end)
