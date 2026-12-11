-- scenarios/lua/fire_engines.lua (B0537): the recipe of the fire-engine cases (scenarios/diff/b0537_fire_engines*.lua),
-- the runner's scenarios/evidence/original-automata/automata_probe.lua as a library: two fire stations, a block of
-- libraries and kiosks inside a road ring, the fire torch with the clock running, the fire engines dispatched, and
-- the automata counts (vehicles, pedestrians, aircraft, watercraft: port("automata")) every 30 frames.
-- fire_engines_case(name, running): the case, with the automata held paused before every step (running false, the
-- harness default on both binaries) or let run (running true: sc4test.automata_running on the port, the harness
-- copy with SC4E2E_AUTOMATA=1 on the original). On the port the values are compared with the original's recording.
use("play")

local NETS = { Road = 0, Street = 3 }

local function net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", NETS[kind], x1, z1, x2, z2, false)
  value(tag, tostring(st))
  frames(2)
end

local function lot(pat, x, z, facing, tag)
  local l = lot_named(PLAY.LOTS[pat] or pat)
  if not l then
    value(tag, "no catalog lot " .. pat)
    return nil
  end
  local w, d = l.w, l.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", l.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  frames(2)
  value(tag, tostring(st) .. " " .. l.name .. " " .. x .. "," .. z .. " " .. w .. "x" .. d .. " f" .. facing)
  return st
end

local function place_any(pat, cands, tag)
  local i = 1
  while cands[i] do
    local c = cands[i]
    if lot(pat, c[1], c[2], c[3], tag .. "." .. i) == 0 then return true end
    i = i + 1
  end
  return false
end

local SEEN = { max = 0 }
local function auto(tag)
  local v, p, a, w = port("automata")
  value(tag .. ".automata", tostring(v) .. " " .. tostring(p) .. " " .. tostring(a) .. " " .. tostring(w))
  value(tag .. ".fire", count("Fire") or "nil")
  value(tag .. ".building", count("Building") or "nil")
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  if type(v) == "number" and v > SEEN.max then SEEN.max = v end
end

local function run_slow(n, tag)
  call("SimSpeedSlow")
  local k = 1
  while k * 30 <= n do
    frames(30)
    auto(tag .. k)
    k = k + 1
  end
  call("SimSpeedPause")
  frames(3)
end

function fire_engines_case(name, running)
  if running then port("automata_running", true) end
  case(name, function()
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 2000000)
    -- A road ring round the block (x 18..46, z 22..42) and a road through its middle row.
    net("Road", 18, 22, 46, 22, "road.n")
    net("Road", 18, 42, 46, 42, "road.s")
    net("Road", 18, 22, 18, 42, "road.w")
    net("Road", 46, 22, 46, 42, "road.e")
    net("Road", 18, 32, 46, 32, "road.mid")
    -- The town: libraries and kiosks between the ring and the middle road.
    local k = 0
    local i = 0
    while i <= 3 do
      local j = 0
      while j <= 1 do
        k = k + 1
        local x, z = 24 + i * 4, 28 + j * 5
        if math.mod(k, 2) == 0 then lot("CV1x1_PoliceKiosk", x, z, 0, "town" .. k)
        else lot("CV2x2_SmallLibrary", x, z, 0, "town" .. k) end
        j = j + 1
      end
      i = i + 1
    end
    place_any("fire", { { 19, 24, 0 }, { 19, 24, 1 }, { 19, 26, 3 }, { 20, 23, 0 }, { 19, 28, 1 } }, "station_w")
    place_any("fire", { { 43, 24, 0 }, { 44, 24, 1 }, { 44, 26, 1 }, { 43, 23, 0 }, { 44, 28, 3 } }, "station_e")
    frames(10)
    auto("t0")
    call("SetViewTarget", "cell", 32, 28)
    frames(30)
    -- The torch with the clock running (a paused click lit nothing on the original), then a held
    -- drag over the library as a second try.
    call("SimSpeedSlow")
    local tool, why = port("invoke_disaster", tonumber("a9de8784", 16))
    value("torch.tool", tostring(tool or why))
    frames(5)
    local ok, cwhy = port("map_click", 32, 28, "left")
    value("torch.click", tostring(ok or cwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    frames(30)
    auto("lit")
    if (count("Fire") or 0) == 0 and port_has("map_drag") then
      local dk, dw = port("map_drag", 32, 28, 33, 29, "left")
      value("torch.drag", tostring(dk or dw))
      wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
      frames(30)
      auto("lit2")
    end
    call("Cancel")
    call("SimSpeedPause")
    frames(2)
    run_slow(90, "burn")
    local dtool = call("DispatchFireTool")
    value("dispatch.tool", tostring(dtool))
    frames(2)
    local dok, dwhy = port("map_click", 32, 28, "left")
    value("dispatch.click", tostring(dok or dwhy))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    call("Cancel")
    frames(2)
    auto("dispatched")
    run_slow(600, "after")
    value("max_vehicles", SEEN.max)
    snapshot("end")
    if sc4test and sc4test.binary == "port" then
      local n = compare_original()
      expect(n == 0, "the original's recording of " .. name .. ": " .. tostring(n) .. " values differ")
    end
  end)
  if running then port("automata_running", false) end
end
