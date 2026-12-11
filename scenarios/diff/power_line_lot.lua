-- scenarios/diff/power_line_lot.lua: U7 (power is never detected). In London/Kensington, paused:
-- clear a box, plop a coal power plant (Up4x4_CoalPowerPlant, lot IID 0x02000002, facing 0; the
-- lot lands on cells 13..16 x 10..13), then the owner's layout (.tasks/port-ui/U7-power-zones.png):
--   A  residential zone touching the plant lot (17..19 x 10..13);
--   B  residential zone across one road from A (road x = 21, zone 22..24 x 10..13);
--   C  residential zone at the end of a power line from the plant (line x = 15, z 14..24; zone
--      14..16 x 25..27) and a police kiosk (CV1x1_PoliceKiosk, 0x6bb942d7) beside the line (16, 20);
--   D  a residential zone away from the rest (30..32 x 25..27).
-- Arguments ox:<n> oz:<n> shift the whole layout (default 90 10: an undeveloped corner of
-- Kensington, so no power bits saved with the city reach it).
-- Then a few days unpaused and a dump. The dump's `sim power` record (cISC4PowerSimulator
-- production/consumption/plants/powered/unpowered) and the `lot ... power=` fields
-- (cISC4Lot::GetHasPower) give the power result on both sides.
-- Commands (scenarios/gen/lots.lua, gen/networks.lua, gen/zones.lua): PlaceLot <IID> <x> <z>
-- <facing> <plop effects> <bool> (0x100707ab1), PlaceNetwork <type> x1 z1 x2 z2 <drag>
-- (0x100707c7c), PlaceZone <zone> x1 z1 x2 z2 (0x10070711d). Arguments: those of the prelude, plus
-- days:<n> (default 40: the power cycle redoes the grid once a month, DoMonthlySimulation
-- 0x1002108c0 -> DoIdle 0x1002116ec).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "diff.power_line_lot" })

local COAL = tonumber("02000002", 16)
local KIOSK = tonumber("6bb942d7", 16)

-- "powered/wired" cell counts of the rectangle from sc4test.power (IsPowered/IsWired of the
-- city's power simulator, both sides); nil when the probe is missing.
local function power_of(x1, z1, x2, z2)
  if not port_has("power") then return nil end
  local p, w = 0, 0
  local x = x1
  while x <= x2 do
    local z = z1
    while z <= z2 do
      local a, b = port("power", x, z)
      p = p + (a or 0)
      w = w + (b or 0)
      z = z + 1
    end
    x = x + 1
  end
  return p .. "/" .. w
end

main(function()
  case("diff.power_line_lot", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    -- The power simulator does nothing until 0x6ac284f3 (DoMessage 0x100210248 sets +0x20, which
    -- DoIdle 0x1002116ec needs), posted by cSC4RegionalCity::CreateSymmetricConnections
    -- (0x1003b1ab6) on the terrain's 0xca63d517. The terrain sends that from its second animation
    -- tick (0x1007375cd) or from ReconcileEdgesWithNeighboringCities (0x10073f916), which returns
    -- at once with popup dialogs off. So popups are on for the frames after the load, as in a
    -- player's game, and off again for the rest.
    call("SetPopupModalDialogsEnabled", true)
    frames(settle)
    call("SetPopupModalDialogsEnabled", false)

    -- Every cell below is shifted by (ox, oz).
    local ox, oz = argnum("ox", 90), argnum("oz", 10)
    call("Demolish", 8 + ox, 6 + oz, 48 + ox, 30 + oz, "None")
    frames(5)
    value("plant.status", call("PlaceLot", COAL, 12 + ox, 12 + oz, 0, false, false))
    frames(5)
    value("road.status", call("PlaceNetwork", "Road", 21 + ox, 8 + oz, 21 + ox, 16 + oz, false))
    frames(5)
    value("line.status", call("PlaceNetwork", "PowerLine", 15 + ox, 14 + oz, 15 + ox, 24 + oz, false))
    frames(5)
    value("kiosk.status", call("PlaceLot", KIOSK, 16 + ox, 20 + oz, 0, false, false))
    frames(5)
    local AREAS = {
      plant = { 13, 10, 16, 13 }, line = { 15, 14, 15, 24 }, kiosk = { 16, 20, 16, 20 },
      A = { 17, 10, 19, 13 }, B = { 22, 10, 24, 13 }, C = { 14, 25, 16, 27 }, D = { 30, 25, 32, 27 },
    }
    local AREA_NAMES = { "plant", "line", "kiosk", "A", "B", "C", "D" }
    local function probe(tag)
      local k = 1
      while AREA_NAMES[k] do
        local r = AREAS[AREA_NAMES[k]]
        local v = power_of(r[1] + ox, r[2] + oz, r[3] + ox, r[4] + oz)
        if v then value(tag .. ".power." .. AREA_NAMES[k], v) end
        k = k + 1
      end
      -- Kensington's own powered houses (lots 14..17 x 66..72, power=1 in the save), unshifted.
      local v = power_of(14, 66, 17, 72)
      if v then value(tag .. ".power.city", v) end
    end
    local zones = { A = { 17, 10, 19, 13 }, B = { 22, 10, 24, 13 }, C = { 14, 25, 16, 27 }, D = { 30, 25, 32, 27 } }
    local names = { "A", "B", "C", "D" }
    local i = 1
    while names[i] do
      local r = zones[names[i]]
      local zst, zcost = call("PlaceZone", 1, r[1] + ox, r[2] + oz, r[3] + ox, r[4] + oz)
      value("zone." .. names[i], tostring(zst) .. " " .. tostring(zcost))
      frames(5)
      i = i + 1
    end
    value("buildings.plant", count("Building", 13 + ox, 10 + oz, 16 + ox, 13 + oz))
    value("buildings.kiosk", count("Building", 16 + ox, 20 + oz, 16 + ox, 20 + oz))
    value("lines", count({ "Network", "PowerPole", "PowerLine" }, 15 + ox, 14 + oz, 15 + ox, 24 + oz))
    probe("placed")
    port("dump")

    local n = argnum("days", 40)
    call("SimSpeedFast")
    value("moved", days(n))
    call("SimSpeedPause")
    frames(5)
    probe("after")
    port("dump")
    leave_city()
  end)
end)
