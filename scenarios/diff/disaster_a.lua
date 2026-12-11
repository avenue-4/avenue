-- scenarios/diff/disaster_a.lua: eight disasters of the god tab's menu, one case each, on the same
-- small plopped town in the original and in the port (the setup of scenarios/diff/disasters.lua):
-- fire (the torch), earthquake, tornado, volcano, meteor, UFO, robot attack, riot (pipe burst: see sim_disaster_managers),
-- then lightning and the truckasaurus (no recording of the original: checked by the town's own rules, below) and the
-- wind turbine's animation (anim_wind).
-- Each case: a new small city, established, paused; a 4x4 block of 2x2 libraries, police kiosks
-- and a wind plant around the centre; snapshot t0; sc4test.invoke_disaster(id) and a left click
-- on the block's centre cell; then four steps of 60 frames at slow speed with a snapshot each
-- (t1..t4): funds, occupant counts by type, automata, effects, the disaster layer.
-- Disaster ids as InvokeDisaster takes them (see disasters.lua for the exemplars).
-- Checks of every case, on top of the comparison with the original's recording (the first eight cases): the plopped
-- town stands whole before the disaster (17 buildings: 16 lots and the wind plant), no fire burns before it, InvokeDisaster
-- arms a tool, the click on the centre is accepted, and the disaster only destroys: the town has no more buildings
-- at t4 than at t0 (nothing is zoned, so nothing can grow).
-- Run: tools/sc4diff.py scenarios/diff/disaster_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "disaster_a.fire", "disaster_a.earthquake", "disaster_a.tornado", "disaster_a.volcano", "disaster_a.meteor", "disaster_a.ufo", "disaster_a.robot", "disaster_a.riot" })

local DISASTERS = {
  { "fire", "a9de8784" },
  { "earthquake", "00000002" },
  { "tornado", "00000006" },
  { "volcano", "00000001" },
  { "meteor", "00000005" },
  { "ufo", "4b9547f1" },
  { "robot", "0a760f65" },
  { "riot", "4a38206d" },
  { "lightning", "00000007" },
  { "truckasaurus", "0c059a77" },
  -- pipeburst is covered by sim_disaster_managers::a_pipe_burst_ends: the original binary crashes on AttemptDisasterStart here.
}

local CX, CZ = 32, 32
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

--- The town; returns how many of its 17 lots the game accepted.
local function town()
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

-- The pipe burst needs a water pipe under the click cell (the original crashes without one):
-- a pipe line along the centre column and a water tower at its south end.
local function pipes()
  value("pipe", tostring(call("PlaceNetwork", "Pipe", CX, CZ - 6, CX, CZ + 12, false)))
  place("Uw1x1_Water Tower", CX + 1, CZ + 10, "place_tower")
end

--- Writes the snapshot `t` and returns what it counted: { funds, n = { <kind> = count } } (no extra game calls).
local function snap(t)
  local p = t .. "."
  local rec = { n = {} }
  rec.funds = port("funds")
  value(p .. "funds", rec.funds or "nil")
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
  return rec
end

local function base(with_pipes)
  if not open_region("Timbuktu") then return false end
  if not new_city("small") then return false end
  must("SimSpeedPause")
  must("SetCityEstablished", true)
  frames(5)
  local placed = town()
  if with_pipes then pipes() end
  frames(10)
  call("SetViewTarget", "cell", CX, CZ)
  frames(30)
  return true, placed
end

local function disaster_case(name, hex)
  case("disaster_a." .. name, function()
    local up, placed = base(false)
    if not up then return end
    local s0 = snap("t0")
    local tool, why = port("invoke_disaster", tonumber(hex, 16))
    value("tool", tostring(tool or why))
    frames(5)
    local ok, cwhy = port("map_click", CX, CZ, "left")
    value("click", tostring(ok or cwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    call("SimSpeedSlow")
    local s4
    for k = 1, 4 do
      frames(60)
      s4 = snap("t" .. k)
    end
    if sc4test then
      expect_eq(placed, 17, "the town's lots all went in")
      expect_eq(s0.n.Building, 17, "the town stands before the disaster")
      expect_eq(s0.n.Fire, 0, "no fire burns before the disaster")
      expect(tool ~= nil, "InvokeDisaster armed no tool: " .. tostring(why))
      expect_eq(ok, true, "the click on the town's centre was refused: " .. tostring(cwhy))
      expect((s4.n.Building or 0) <= s0.n.Building, "the disaster left more buildings (" .. tostring(s4.n.Building) .. ") than before")
    end
    must("SimSpeedPause")
    call("Cancel")
    frames(5)
    port("dump")
    leave_city()
  end)
end

-- The wind turbine's animation (B0394): the plant's animated model exists, and its frame moves while the simulation
-- runs with the camera on it (a frame sum that never changes is an animation that does not run).
local function anim_case()
  case("disaster_a.anim_wind", function()
    if not base(false) then return end
    call("SetViewTarget", "cell", CX, CZ + 7)
    for _ = 1, 5 do
      call("ZoomIn")
      frames(3)
    end
    call("SetViewTarget", "cell", CX, CZ + 7)
    frames(30)
    snap("paused0")
    local an0, fs0 = nil, nil
    if port_has("anim") then an0, fs0 = port("anim") end
    value("anim.paused0", tostring(an0) .. "/" .. tostring(fs0))
    call("SimSpeedSlow")
    frames(60)
    local an1, fs1 = nil, nil
    if port_has("anim") then an1, fs1 = port("anim") end
    value("anim.run1", tostring(an1) .. "/" .. tostring(fs1))
    frames(120)
    local an2, fs2 = nil, nil
    if port_has("anim") then an2, fs2 = port("anim") end
    value("anim.run3", tostring(an2) .. "/" .. tostring(fs2))
    must("SimSpeedPause")
    if port_has("anim") then
      expect((an0 or 0) >= 1, "no animated model instance with the wind plant standing")
      expect(fs2 ~= fs0, "the animated frames did not move while the simulation ran (sum " .. tostring(fs0) .. ")")
    end
    leave_city()
  end)
end

main(function()
  local i = 1
  while DISASTERS[i] do
    disaster_case(DISASTERS[i][1], DISASTERS[i][2])
    i = i + 1
  end
  anim_case()
end)
