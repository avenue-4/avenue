-- scenarios/diff/reload_sims.lua: power and water after the city is saved and loaded again
-- (exit to the region and back, the mayor robot's `reenter`), with popup dialogs off and with
-- them on for the settle frames (play.lua's play_open_city, the robot's mayor_reenter since
-- 2026-11-18).
--
-- Why: the robot's 2026-11-18 run exited and came back in month 2 with popups off; from then on
-- its power stayed 173/5999, the block it had zoned just before never got power (the owner's
-- screenshot: the no-power zot on every lot north of the trunk) and its pump and tower gave 0
-- (cISC4PlumbingSimulator::GetWaterProducerInfo 0x1000a0f2c: capacity 20000 and 2400, efficiency
-- 0.00, not polluted, the lot powered). The power and plumbing simulators run nothing until
-- 0x6ac284f3 (cSC4PowerSimulator::DoIdle 0x1002116ec and cSC4PlumbingSimulator::DoIdle
-- 0x10009d7a6 return at once without +0x20, which only that message sets), posted by
-- cSC4RegionalCity::CreateSymmetricConnections (0x1003b1ab6) on the terrain's 0xca63d517, which
-- ReconcileEdgesWithNeighboringCities (0x10073f916) sends only with popups on, or the terrain
-- view's second animation tick (cSTETerrain::DoAnimationTick 0x10073759e).
--
-- A new small Timbuktu tile, paused: a coal plant (Up4x4_CoalPowerPlant at 10,10 facing north,
-- cells 10..13 x 10..13), a road along row 9 (x 8..30, "the trunk"), a water tower at 15,11 and
-- a residential block A south of the trunk (16..24 x 10..12, one cell past the plant's wire
-- neighbourhood: UpdateWireBits 0x100212eb4, +0x314 = 2). Phase 1: `months:` months (default 3).
-- Phase 2: block B north of the trunk (16..24 x 6..8, across the road from A, as the robot's
-- block was across its trunk), then at once the exit and return with popups off; a second
-- tower; the months. Phase 3: the exit and return with popups on for the settle frames; a third
-- tower and block C north of the trunk (26..30 x 6..8); the months. Values per phase: the
-- dump's `sim plumbing capacity=` (water_cap) and `sim power` (power_cons, powered,
-- unpowered) of the last snapshot, and the powered/wired cells of A, B and C (sc4test.power:
-- cISC4PowerSimulator IsPowered/IsWired, both binaries).
-- Checked (what a reload must not lose): at the end of each phase the coal plant's production is positive, the water
-- capacity is within a tenth of the phase before or higher (towers are only added), and block A keeps at least the wired cells it
-- had; each exit and return succeeds and brings back the city under the same name.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local BLOCKS = { A = { 16, 10, 24, 12 }, B = { 16, 6, 24, 8 }, C = { 26, 6, 30, 8 } }

-- Powered and wired cell counts of a box (sc4test.power, both binaries); nil, nil without the probe.
local function power_counts(b)
  if not port_has("power") then return nil, nil end
  local p, w = 0, 0
  local x = b[1]
  while x <= b[3] do
    local z = b[2]
    while z <= b[4] do
      local a, c = port("power", x, z)
      p = p + (a or 0)
      w = w + (c or 0)
      z = z + 1
    end
    x = x + 1
  end
  return p, w
end

-- "powered/wired" cells of a box as text; "-" without the probe.
local function power_of(b)
  local p, w = power_counts(b)
  if p == nil then return "-" end
  return p .. "/" .. w
end

local function months(n, tag)
  local i = 1
  local s = nil
  while i <= n do
    if not advance_month() then
      fail_at(1, "the date did not move (" .. tag .. ")")
      return nil
    end
    s = snapshot(tag .. "." .. i)
    i = i + 1
  end
  return s
end

-- What the previous phase measured (water capacity, wired cells of block A), for the checks of the next one.
local LAST = { water_cap = nil, wired_a = nil }

local function report(tag, s)
  local cap, prod = snapnum(s, "water_cap"), snapnum(s, "power_prod")
  local _, wired_a = power_counts(BLOCKS.A)
  if s then
    expect(prod > 0, tag .. ": the coal plant produces no power")
    -- The capacity drifts by a unit or so from month to month; losing a tenth of it is a loss.
    if LAST.water_cap ~= nil then
      expect(cap >= LAST.water_cap * 0.9, tag .. ": the water capacity fell from " .. LAST.water_cap .. " to " .. cap)
    end
  end
  if wired_a ~= nil and LAST.wired_a ~= nil then
    expect(wired_a >= LAST.wired_a, tag .. ": block A lost wired cells (" .. LAST.wired_a .. " -> " .. wired_a .. ")")
  end
  LAST.water_cap, LAST.wired_a = cap, wired_a
  value(tag .. ".water_cap", snapnum(s, "water_cap"))
  value(tag .. ".power", snapnum(s, "power_cons") .. "/" .. snapnum(s, "power_prod") .. " powered " .. snapnum(s, "powered") .. " unpowered " .. snapnum(s, "unpowered"))
  value(tag .. ".A", power_of(BLOCKS.A))
  value(tag .. ".B", power_of(BLOCKS.B))
  value(tag .. ".C", power_of(BLOCKS.C))
end

-- SaveCity, QuitCity true, LoadCity of the same name; `popups`: popup dialogs on for the settle
-- frames after the load, as play_open_city does.
local function reenter(name, popups)
  call("SaveCity")
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  if popups then call("SetPopupModalDialogsEnabled", true) end
  frames(settle)
  if popups then call("SetPopupModalDialogsEnabled", false) end
  call("SimSpeedPause")
  frames(5)
  return true
end

main(function()
  case("diff.reload_sims", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    local n = argnum("months", 3)
    step_lot("coal", 10, 10, 0, "plant")
    step_net("Road", 8, 9, 30, 9, "trunk")
    step_lot("tower", 15, 11, 0, "tower1")
    step_zone(1, BLOCKS.A[1], BLOCKS.A[2], BLOCKS.A[3], BLOCKS.A[4], "A")
    snapshot("m0")
    local s = months(n, "p1")
    if not s then return end
    report("p1", s)
    local _, name = call("GetCityName")
    name = name or "Playville"
    value("city.name", tostring(name))
    step_zone(1, BLOCKS.B[1], BLOCKS.B[2], BLOCKS.B[3], BLOCKS.B[4], "B")
    if not reenter(name, false) then return fail_at(1, "the exit and return with popups off did not bring the city back") end
    local _, back = call("GetCityName")
    expect_eq(back, name, "the city's name after the reload with popups off")
    snapshot("p2.reloaded")
    step_lot("tower", 15, 13, 0, "tower2")
    s = months(n, "p2")
    if not s then return end
    report("p2", s)
    if not reenter(name, true) then return fail_at(1, "the exit and return with popups on did not bring the city back") end
    _, back = call("GetCityName")
    expect_eq(back, name, "the city's name after the reload with popups on")
    snapshot("p3.reloaded")
    step_lot("tower", 17, 14, 0, "tower3")
    step_zone(1, BLOCKS.C[1], BLOCKS.C[2], BLOCKS.C[3], BLOCKS.C[4], "C")
    s = months(n, "p3")
    if not s then return end
    report("p3", s)
    leave_city()
  end)
end)
