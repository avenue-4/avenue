-- scenarios/regress/sys_01_highway_elevated_ground.lua: an elevated highway and a ground-level highway cross a
-- founded tile, an avenue runs between them and two avenues stand in as the on-ramps; two game months pass.
--
-- Behaviour: PlaceNetwork (0x100707c7c) lays straight Highway (2, elevated) and GroundHighway (12) segments and
-- an Avenue (6); each must leave network occupants in its box (cell kind "network" in the port) and the
-- highways are legal straight drags (scenarios/gen/networks.lua: every highway straight_x/straight_z answers 0).
-- The avenues that cross the highways are the ramps' stand-ins: the original decides on the crossing, so their
-- status is only recorded. The monthly budget snapshot (month_expense) must stay a finite number while the
-- transit upkeep runs. Highway tollbooths (PlaceLot of the groundhighway exemplar) are tried, not required.
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("invariants")

-- PlaceNetwork's type numbers (0x100707c7c; scenarios/gen/networks.lua).
local NETS = { Road = 0, Rail = 1, Highway = 2, Street = 3, Pipe = 4, PowerLine = 5, Avenue = 6,
  Subway = 7, LightRail = 8, Monorail = 9, OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }
local UNDER = { Pipe = true, Subway = true }

-- A finite number: not nil, not NaN (x ~= x), not absurdly large.
local function finite(x)
  local n = tonumber(x)
  return n ~= nil and n == n and n > -1e12 and n < 1e12
end

-- A fresh small Timbuktu tile, founded, paused, rich, no budget guard (bonds would be a second thing to watch).
local function fresh(name)
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  call("SetCityName", name)
  port("deposit", 2000000)
  return true
end

-- Network occupants of an inclusive box.
local function box(x1, z1, x2, z2)
  return count("Network", math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)) or 0
end

-- PlaceNetwork of a straight segment. `want` is the status that must come back (default 0); "any" only records it.
-- A placed surface segment must leave a network occupant in its box. Returns the status.
local function net(kind, x1, z1, x2, z2, tag, want)
  local st = call("PlaceNetwork", NETS[kind], x1, z1, x2, z2, false)
  value(tag, tostring(st) .. " " .. kind .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  frames(2)
  if want ~= "any" then expect_eq(st, want or 0, "PlaceNetwork " .. kind .. " " .. tag) end
  if st == 0 and not UNDER[kind] then
    local n = box(x1, z1, x2, z2)
    if kind == "PowerLine" then
      n = count({ "Network", "PowerPole", "PowerLine" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)) or 0
    end
    value(tag .. ".occupants", n)
    expect(n > 0, "no " .. kind .. " occupant after " .. tag)
  end
  return st
end

-- A refusal is the game's own answer (2) or success (0); anything else is a broken command.
local function clean(st, what)
  return expect(st == 0 or st == 2, what .. ": status " .. tostring(st) .. " (want 0 or 2)")
end

-- PlaceLot of a catalog lot (role or exemplar-name fragment), top-left cell (x, z). Returns status, buildings.
local function lot(pat, x, z, facing, tag)
  local l = lot_named(PLAY.LOTS[pat] or pat)
  if not l then
    value(tag, "no catalog lot " .. pat)
    return nil, 0
  end
  facing = facing or 0
  local w, d = l.w, l.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", l.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  frames(2)
  local nb = 0
  if st == 0 then nb = count("Building", x, z, x + w - 1, z + d - 1) or 0 end
  value(tag, tostring(st) .. " " .. l.name .. " " .. x .. "," .. z .. " " .. w .. "x" .. d .. " b=" .. nb)
  return st, nb
end

-- Tries each candidate { x, z, facing } until one is accepted. Returns true and the cell, or false.
local function place_any(pat, cands, tag)
  local i = 1
  while cands[i] do
    local c = cands[i]
    local st = lot(pat, c[1], c[2], c[3] or 0, tag .. "." .. i)
    if st == 0 then return true, c[1], c[2] end
    i = i + 1
  end
  return false
end

-- Candidate sites for a lot on or beside a line through (x, z): on it first, then off to each side, then turned.
local function around(x, z)
  return { { x, z, 0 }, { x, z - 1, 0 }, { x, z + 1, 0 }, { x, z - 2, 0 }, { x, z + 2, 0 },
    { x, z, 1 }, { x - 1, z, 1 }, { x + 1, z, 1 }, { x, z - 3, 0 }, { x, z + 3, 0 } }
end

-- One game month (the clock must move), the snapshot of it and the city's own consistency.
local function month(tag)
  local moved = advance_month()
  value("moved." .. tag, tostring(moved))
  expect(moved or sim_day() == nil, "the date did not move in " .. tag)
  return snapshot(tag)
end

-- Still in the city and the port's own consistency check (a no-op in the original).
local function sound(tag)
  expect(in_city(), tag .. ": the city is gone")
  check_invariants()
end

-- Occupant counts of the whole city as `value` lines.
local function counts(tag)
  value(tag .. ".network", count("Network") or "nil")
  value(tag .. ".building", count("Building") or "nil")
  value(tag .. ".fire", count("Fire") or "nil")
  value(tag .. ".automaton", count("Automaton") or "nil")
end

-- The disaster menu's way in (cSC4View3DWin::InvokeDisaster 0x100783e2a + a left click on the cell, as
-- diff/disasters.lua). false when the port's entries are missing or the tool did not arm.
local function disaster(hex, x, z)
  if not (port_has("invoke_disaster") and port_has("map_click")) then return false end
  call("SetViewTarget", "cell", x, z)
  frames(30)
  local tool, why = port("invoke_disaster", tonumber(hex, 16))
  value("tool", tostring(tool or why))
  frames(5)
  local ok, cwhy = port("map_click", x, z, "left")
  value("click", tostring(ok or cwhy))
  wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
  return tool ~= nil
end

-- Runs the paused city at slow speed for n frames in blocks of 30 (counts after each), then pauses it again.
local function run_slow(n, tag)
  call("SimSpeedSlow")
  local k = 1
  while k * 30 <= n do
    frames(30)
    counts(tag .. k)
    k = k + 1
  end
  call("SimSpeedPause")
  call("Cancel")
  frames(3)
end

-- A 4x4 grid of 2x2 libraries and 1x1 police kiosks around (cx, cz), as diff/disasters.lua. Returns the buildings.
local function plop_town(cx, cz, tag)
  local k = 0
  local i = 0
  while i <= 3 do
    local j = 0
    while j <= 3 do
      k = k + 1
      local x, z = cx - 6 + i * 3, cz - 6 + j * 3
      if math.mod(k, 2) == 0 then
        lot("CV1x1_PoliceKiosk", x, z, 0, tag .. k)
      else
        lot("CV2x2_SmallLibrary", x, z, 0, tag .. k)
      end
      j = j + 1
    end
    i = i + 1
  end
  local n = count("Building", cx - 7, cz - 7, cx + 6, cz + 6) or 0
  value(tag .. ".buildings", n)
  return n
end

-- Save, leave to the region, enter the same city again (popups on for the settle frames, as diff/reload_props.lua).
local function reenter(fallback)
  local _, cur = call("GetCityName")
  local name = cur or fallback
  call("SaveCity")
  frames(10)
  if not leave_city() then return false end
  expect(in_region(), "not on the region screen after leaving the city")
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  frames(2)
  return true
end

main(function()
  case("sys.01_highway_elevated_ground", function()
    if not fresh("Sys01Highway") then return end
    step_lot("coal", 9, 2, 0, "plant")
    net("Highway", 6, 20, 56, 20, "hw_elevated")
    net("GroundHighway", 6, 44, 56, 44, "hw_ground")
    net("Avenue", 6, 32, 56, 32, "avenue_mid")
    local r1 = net("Avenue", 16, 20, 16, 44, "ramp_west", "any")
    local r2 = net("Avenue", 46, 20, 46, 44, "ramp_east", "any")
    clean(r1, "west ramp avenue")
    clean(r2, "east ramp avenue")
    if port_has("cell") then
      expect_eq(port("cell", 30, 20), "network", "elevated highway cell")
      expect_eq(port("cell", 30, 44), "network", "ground highway cell")
      expect_eq(port("cell", 30, 32), "network", "avenue cell")
    end
    local toll = lot("Utils2x1_TollBooth_groundhighway", 30, 43, 0, "toll_ground")
    value("toll.status", tostring(toll))
    local total = box(6, 20, 56, 44)
    value("network.total", total)
    expect(total >= 60, "too few network occupants for three long segments: " .. total)
    local s1 = month("m1")
    local s2 = month("m2")
    if s2 then
      value("upkeep.m1", snapnum(s1, "month_expense"))
      value("upkeep.m2", snapnum(s2, "month_expense"))
      expect(finite(snapnum(s2, "month_expense")), "month_expense is not finite")
      expect(finite(snapnum(s2, "funds")), "funds is not finite")
    end
    expect_eq(box(6, 20, 56, 20) > 0, true, "the elevated highway is still there after two months")
    sound("end")
  end)
end)
finish()
