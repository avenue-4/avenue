-- scenarios/diff/disasters.lua: every item of the god tab's disaster menu, one case each, on the
-- same small plopped town in the original and in the port (tools/sc4diff.py, tools/sc4 robot),
-- plus the wind turbine's animation. What each case measures is written as `value` lines, so
-- tools/e2e_compare.py and `tools/sc4 robot summary` compare the two runs without eyes.
--
-- The menu's items are the exemplars {0x6534284a, 0x29b6c670, id} of SimCity_1.dat (read with
-- tools/sc4lotcat.py's reader; 0x4a08c700 effect name, 0x4a08c701 disaster manager):
--   volcano 0x1 (effect "volcano", manager 0xc4c90997), earthquake 0x2 ("earthquake",
--   0x42963812), pipe burst 0x3 (group 1, 0x4a1332e8), meteor 0x5 ("MeteorStrike", 0x6a6d0ee7),
--   tornado 0x6 ("tornado", 0x02963821), lightning 0x7 ("LightningStrike"), riot 0x4a38206d
--   (group 1), robot attack 0x0a760f65 ("robot_attack", 0xca9c3da7), truckasaurus 0x0c059a77
--   ("tsaurus_attack", 0x6a6d0ee7), UFO 0x4b9547f1 ("ufo", 0x6a6d0ee7); the fire item is the
--   torch, InvokeDisaster's 0xa9de8784 (FlameItem 0x4's 0x8a2602bb).
-- Each case: a new small Timbuktu city, established, paused; a 4x4 block of 2x2 libraries, police
-- kiosks and a wind plant around the centre; snapshot t0; sc4test.invoke_disaster(id)
-- (cSC4View3DWin::InvokeDisaster 0x100783e2a, what the menu item does) and a left click on the
-- block's centre cell (the effect disaster tool's OnMouseUpL 0x1003bb510 -> the manager's
-- StartDisasterEffect 0x10044c356); then the simulation at normal speed, a snapshot every 60
-- frames (t1..t6); then a dump.
-- A snapshot (`dis.<case>.<t>.<field>`, value() adds the case name): funds; occupant counts by type name (GetOccupantCount:
-- Building, Fire, Automaton, Vehicle, Pedestrian, Aircraft, Prop, Flora); the automata managers'
-- counts (sc4test.automata); the effects manager's stats (sc4test.effects: active effects N/A/F/T,
-- particle systems, particles); the disaster layer (ongoing, locations); animated models (count,
-- frame sum). Owner reports: B0393 (robot/UFO never seen), B0379 (meteor drawn as a square),
-- B0394 (wind turbine blades still).
-- Checks of every disaster case (no recording of the original exists for this script, so they follow the plan's own
-- rules): the plopped town stands whole before the disaster (17 buildings: 16 lots and the wind plant), no fire burns
-- before it, InvokeDisaster arms a tool, the click on the centre is accepted, and the disaster only destroys: no more
-- buildings at t6 than at t0 (nothing is zoned, so nothing can grow). anim_wind checks that an animated model exists and
-- that its frame sum moves while the simulation runs. The same cases with a recording of the original are
-- disaster_a.lua's (which also carries lightning, truckasaurus and anim_wind).
-- Arguments: those of the prelude (only:<case> runs one case).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

DISASTERS = {
  { "fire", "a9de8784" },
  { "volcano", "00000001" },
  { "earthquake", "00000002" },
  { "pipeburst", "00000003" },
  { "meteor", "00000005" },
  { "tornado", "00000006" },
  { "lightning", "00000007" },
  { "riot", "4a38206d" },
  { "robot", "0a760f65" },
  { "truckasaurus", "0c059a77" },
  { "ufo", "4b9547f1" },
}

local CX, CZ = 32, 32  -- the block's centre cell (small city: 64x64)
local KINDS = { "Building", "Fire", "Automaton", "Vehicle", "Pedestrian", "Aircraft", "Prop", "Flora" }

local function place(name, x1, z1, tag)
  local l = lot_named(name)
  if not l then
    value(tag, "no-catalog-lot")
    return nil
  end
  local st = call("PlaceLot", l.id, x1 + math.floor(l.w / 2), z1 + math.floor(l.d / 2), 0, false, false)
  value(tag, tostring(st))
  return st
end

--- The town: 2x2 libraries and police kiosks in a 4x4 grid with one free cell between them,
--- around (CX, CZ); a wind plant south of it. Returns how many of its 17 lots the game accepted.
local function town(c)
  local placed = 0
  local k = 0
  for i = 0, 3 do
    for j = 0, 3 do
      k = k + 1
      local x, z = CX - 6 + i * 3, CZ - 6 + j * 3
      local st
      if math.mod(k, 2) == 0 then
        st = place("CV1x1_PoliceKiosk", x, z, "place" .. k)
      else
        st = place("CV2x2_SmallLibrary", x, z, "place" .. k)
      end
      if st == 0 then placed = placed + 1 end
    end
  end
  if place("Up2x1_WindPower", CX - 1, CZ + 7, "place_wind") == 0 then placed = placed + 1 end
  return placed
end

--- Writes the snapshot `t` and returns what it counted: { n = { <kind> = count } } (no extra game calls).
local function snap(c, t)
  local p = t .. "."
  local rec = { n = {} }
  value(p .. "funds", port("funds") or "nil")
  local i = 1
  while KINDS[i] do
    rec.n[KINDS[i]] = count(KINDS[i])
    value(p .. "n." .. KINDS[i], rec.n[KINDS[i]] or "nil")
    i = i + 1
  end
  if port_has("automata") then
    local v, pe, a, w = port("automata")
    value(p .. "am", table.concat({ tostring(v), tostring(pe), tostring(a), tostring(w) }, "/"))
  end
  if port_has("effects") then
    local s = port("effects") or ""
    local _, _, en, ea, ef, et = string.find(s, "Active effects: N/(%-?%d+) A/(%-?%d+) F/(%-?%d+) T/(%-?%d+)")
    local _, _, pn, pa = string.find(s, "particle systems: N/(%-?%d+) A/(%-?%d+)")
    local _, _, tp = string.find(s, "total particles: (%-?%d+)")
    value(p .. "fx", table.concat({ tostring(en), tostring(ea), tostring(ef), tostring(et) }, "/"))
    value(p .. "ps", tostring(pn) .. "/" .. tostring(pa))
    value(p .. "particles", tostring(tp))
  end
  if port_has("disaster_state") then
    local on, locs, en = port("disaster_state")
    value(p .. "ds", tostring(on) .. "/" .. tostring(locs) .. "/" .. tostring(en))
  end
  if port_has("anim") then
    local an, fs, ms = port("anim")
    value(p .. "anim", tostring(an) .. "/" .. tostring(fs) .. "/" .. tostring(ms))
    rec.animated, rec.frame_sum = an, fs
  end
  return rec
end

local function base(c)
  if not open_region("Timbuktu") then return false end
  if not new_city("small") then return false end
  must("SimSpeedPause")
  must("SetCityEstablished", true)
  frames(5)
  local placed = town(c)
  frames(10)
  call("SetViewTarget", "cell", CX, CZ)
  frames(30)
  return true, placed
end

local function disaster_case(name, hex)
  case("dis." .. name, function()
    local up, placed = base(name)
    if not up then return end
    local s0 = snap(name, "t0")
    local tool, why = port("invoke_disaster", tonumber(hex, 16))
    value("tool", tostring(tool or why))
    frames(5)
    local ok, cwhy = port("map_click", CX, CZ, "left")
    value("click", tostring(ok or cwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    call("SimSpeedSlow")
    local s6
    for k = 1, 6 do
      frames(60)
      s6 = snap(name, "t" .. k)
    end
    if sc4test then
      expect_eq(placed, 17, "the town's lots all went in")
      expect_eq(s0.n.Building, 17, "the town stands before the disaster")
      expect_eq(s0.n.Fire, 0, "no fire burns before the disaster")
      expect(tool ~= nil, "InvokeDisaster armed no tool: " .. tostring(why))
      expect_eq(ok, true, "the click on the town's centre was refused: " .. tostring(cwhy))
      expect((s6.n.Building or 0) <= s0.n.Building, "the disaster left more buildings (" .. tostring(s6.n.Building) .. ") than before")
    end
    must("SimSpeedPause")
    call("Cancel")
    frames(5)
    port("dump")
    leave_city()
  end)
end

-- The wind turbine (B0394): its animated model's frame must move while the camera is on it.
local function anim_case()
  case("dis.anim_wind", function()
  if not base("anim_wind") then return end
  call("SetViewTarget", "cell", CX, CZ + 7)
  for _ = 1, 5 do call("ZoomIn") frames(3) end
  call("SetViewTarget", "cell", CX, CZ + 7)
  frames(30)
  local s0 = snap("anim_wind", "paused0")
  frames(60)
  snap("anim_wind", "paused1")
  call("SimSpeedSlow")
  local s3
  for k = 1, 3 do
    frames(60)
    s3 = snap("anim_wind", "run" .. k)
  end
  must("SimSpeedPause")
  if port_has("anim") then
    expect((s0.animated or 0) >= 1, "no animated model instance with the wind plant standing")
    expect(s3.frame_sum ~= s0.frame_sum, "the animated frames did not move while the simulation ran (sum " .. tostring(s0.frame_sum) .. ")")
  end
  leave_city()
end)
end

main(function()
  for _, d in ipairs(DISASTERS) do disaster_case(d[1], d[2]) end
  anim_case()
end)
