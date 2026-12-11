-- scenarios/diff/air_c_dispatch.lua: dispatching emergency units and the airports they share the sky with.
--   fire_dispatch_with_stations: a ring-road town with two fire stations; the fire dispatch tool sends exactly one
--     engine to the clicked cell and the pedestrians, aircraft and boats are left alone;
--   fire_dispatch_without_station: the same town with no station: the same click sends nothing;
--   police_dispatch_tool: the police dispatch tool in the same town with a precinct: the tool is the dispatch control,
--     the click is taken, no aircraft or boat appears;
--   airport_municipal_exact: the municipal airport placed east of a town road, its price, its building and its two
--     departments, no aircraft before any simulation time, bulldozed at no charge;
--   airports_side_by_side: the landing strip and the municipal airport on the same road, each at its own price;
--   airport_refused_over_zone: the landing strip dropped onto a residential zone is refused (status 2), nothing is
--     charged and no aircraft appears.
-- Behaviour: a dispatch tool click sends a unit only from a station that has one (the vehicle count of the automata
--   goes from 0 to 1 and stays), a click with no station sends none, an airport's lot price is the price of the
--   original (the terrain decides it), a refused site charges nothing, and aircraft exist only once the simulation
--   has run with an airport (the automata are held paused in this harness, as in the original's recording).
-- Why: the town, the stations, the torch and the dispatch are the recipe of lua/fire_engines.lua whose automata counts
--   the original game produced (evidence/original-snapshots/b0537.fire_engines.txt: vehicles 0 until the dispatch,
--   then 1, pedestrians 24, aircraft 0, boats 0); the airports are those of diff/air_a_strip_municipal.lua (prices
--   20272, 42444 and 45253, status 2 over a zone, a demolish answer that charges nothing). The police and
--   no-station cases have no recording: they check only what follows from the rules above and are not gated.
-- Run: tools/sc4diff.py scenarios/diff/air_c_dispatch.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NETS = { Road = 0, Street = 3 }
local TORCH = "a9de8784" -- the fire torch, as InvokeDisaster takes it

-- ----------------------------------------------------------------------------------------------
-- The ring-road town of lua/fire_engines.lua.

local function net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", NETS[kind], x1, z1, x2, z2, false)
  value(tag, tostring(st))
  expect_eq(st, 0, "PlaceNetwork " .. tag)
  frames(2)
end

-- PlaceLot of a catalog lot with its top-left cell at (x, z); returns the status (nil when the catalog lacks it).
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

-- Tries the candidate { x, z, facing } sites in order; true at the first the game accepts.
local function place_any(pat, cands, tag)
  local i = 1
  while cands[i] do
    local c = cands[i]
    if lot(pat, c[1], c[2], c[3], tag .. "." .. i) == 0 then return true end
    i = i + 1
  end
  return false
end

-- The four automata counts (vehicles, pedestrians, aircraft, watercraft) as numbers.
local function automata(tag)
  local v, p, a, w = port("automata")
  value(tag .. ".automata", tostring(v) .. " " .. tostring(p) .. " " .. tostring(a) .. " " .. tostring(w))
  return v, p, a, w
end

local function run_slow(n, tag, each)
  call("SimSpeedSlow")
  local k = 1
  while k * 30 <= n do
    frames(30)
    local v, p, a, w = automata(tag .. k)
    if each then each(v, p, a, w, k) end
    k = k + 1
  end
  call("SimSpeedPause")
  frames(3)
end

-- A ring of roads round the block (x 18..46, z 22..42), a road through its middle row, libraries and police kiosks
-- between them; the funds are topped up first.
local function ring_town()
  if not play_new_city("Timbuktu", "small") then return false end
  port("deposit", 2000000)
  net("Road", 18, 22, 46, 22, "road.n")
  net("Road", 18, 42, 46, 42, "road.s")
  net("Road", 18, 22, 18, 42, "road.w")
  net("Road", 46, 22, 46, 42, "road.e")
  net("Road", 18, 32, 46, 32, "road.mid")
  local k = 0
  local i = 0
  while i <= 3 do
    local j = 0
    while j <= 1 do
      k = k + 1
      local x, z = 24 + i * 4, 28 + j * 5
      if math.mod(k, 2) == 0 then
        expect_eq(lot("CV1x1_PoliceKiosk", x, z, 0, "town" .. k), 0, "PlaceLot kiosk " .. k)
      else
        expect_eq(lot("CV2x2_SmallLibrary", x, z, 0, "town" .. k), 0, "PlaceLot library " .. k)
      end
      j = j + 1
    end
    i = i + 1
  end
  return true
end

-- Fire stations west and east of the block (the sites of lua/fire_engines.lua).
local function fire_stations()
  expect(place_any("fire", { { 19, 24, 0 }, { 19, 24, 1 }, { 19, 26, 3 }, { 20, 23, 0 }, { 19, 28, 1 } }, "station_w"),
    "no fire station accepted west of the block")
  expect(place_any("fire", { { 43, 24, 0 }, { 44, 24, 1 }, { 44, 26, 1 }, { 43, 23, 0 }, { 44, 28, 3 } }, "station_e"),
    "no fire station accepted east of the block")
end

-- The torch with the clock running (a paused click lit nothing in the original), then dropped; the same as
-- lua/fire_engines.lua before its dispatch.
local function torch_and_burn()
  call("SetViewTarget", "cell", 32, 28)
  frames(30)
  call("SimSpeedSlow")
  local tool, why = port("invoke_disaster", tonumber(TORCH, 16))
  value("torch.tool", tostring(tool or why))
  frames(5)
  local ok, cwhy = port("map_click", 32, 28, "left")
  value("torch.click", tostring(ok or cwhy))
  wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
  frames(30)
  -- A held drag over the library as a second try when the click lit nothing.
  if (count("Fire") or 0) == 0 and port_has("map_drag") then
    local dk, dw = port("map_drag", 32, 28, 33, 29, "left")
    value("torch.drag", tostring(dk or dw))
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    frames(30)
  end
  call("Cancel")
  call("SimSpeedPause")
  frames(2)
  run_slow(90, "burn")
end

-- The dispatch tool (`command`) and a click on the block's centre; returns the command status and the click answer.
local function dispatch(command, tag)
  local st = call(command)
  value(tag .. ".tool", tostring(st))
  frames(2)
  local cls = port("tool")
  value(tag .. ".class", tostring(cls))
  local ok, why = port("map_click", 32, 28, "left")
  value(tag .. ".click", tostring(ok or why))
  wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
  call("Cancel")
  frames(2)
  return st, cls, ok
end

-- ----------------------------------------------------------------------------------------------
-- The airports of diff/air_a_strip_municipal.lua.

-- { department key = { ideal, expenses } } from the dump's department records.
local function dept_table()
  local t = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return t end
  local f = io.open(path, "r")
  if not f then return t end
  for line in f:lines() do
    local _, _, k, ideal, exp = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then t[k] = { tonumber(ideal) or 0, tonumber(exp) or 0 } end
  end
  f:close()
  return t
end

-- The departments whose ideal funding or expenses grew between two tables.
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

-- Coal plant, road x = 11 and x = 19 (joined along z = 41), zones R x 12..15 and I x 7..10; returns the departments.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 50, "road2")
  step_net("Road", 11, 41, 19, 41, "link")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

-- PlaceLot of the catalog lot named `pat` tried at each { x, z, facing } spot (top-left cell of the footprint after
-- the facing swap). Returns { x, z, w, d, cost, status } of the first accepted spot, or nil and the last status.
local function try_lot(pat, tag, spots)
  local l = lot_named(pat)
  expect(l ~= nil, "no catalog lot " .. pat)
  if not l then return nil end
  local st
  local i = 1
  while spots[i] do
    local x, z, f = spots[i][1], spots[i][2], spots[i][3]
    local w, d = l.w, l.d
    if f == 1 or f == 3 then w, d = d, w end
    local before = play_funds()
    st = call("PlaceLot", l.id, x + math.floor(w / 2), z + math.floor(d / 2), f, false, false)
    value(tag .. ".try" .. i, tostring(st) .. " " .. x .. "," .. z .. " f" .. f .. " " .. w .. "x" .. d)
    if st == 0 then
      frames(2)
      local cost = before - play_funds()
      value(tag .. ".cost", cost)
      local b = count("Building", x, z, x + w - 1, z + d - 1)
      value(tag .. ".buildings", b)
      expect_eq(b, 1, tag .. ": buildings on the lot")
      return { x, z, w, d, cost, st }
    end
    i = i + 1
  end
  return nil, st
end

-- East of road x = 19: the sites air_a_strip_municipal.lua tries.
local STRIP_SPOTS = { { 20, 30, 3 }, { 20, 22, 3 }, { 20, 12, 3 }, { 20, 42, 3 }, { 20, 20, 0 } }
local MUNI_SPOTS = { { 20, 12, 3 }, { 20, 30, 3 }, { 20, 8, 0 }, { 20, 20, 0 } }

main(function()
  case("air_c_dispatch.fire_dispatch_with_stations", function()
    if not (port_has("automata") and port_has("map_click") and port_has("invoke_disaster")) then
      return skip("port only: the automata counts and the map clicks are the test kernel's")
    end
    if not ring_town() then return end
    fire_stations()
    frames(10)
    local v0, p0, a0, w0 = automata("t0")
    expect_eq(v0, 0, "vehicles before any dispatch")
    expect_eq(p0, 24, "pedestrians of the town")
    expect_eq(a0, 0, "aircraft in a town with no airport")
    expect_eq(w0, 0, "boats in a town with no water traffic")
    torch_and_burn()
    local st, cls, ok = dispatch("DispatchFireTool", "dispatch")
    expect_eq(st, 0, "DispatchFireTool")
    expect_eq(cls, "cSC4ViewInputControlDispatch", "the tool the fire dispatch command arms")
    expect_eq(ok, true, "the click that sends the engines")
    local v1, p1, a1, w1 = automata("dispatched")
    expect_eq(v1, 1, "vehicles after the dispatch: one engine")
    expect_eq(p1, 24, "pedestrians after the dispatch")
    expect_eq(a1, 0, "aircraft after the dispatch")
    expect_eq(w1, 0, "boats after the dispatch")
    run_slow(150, "after", function(v, p, a, w, k)
      expect_eq(v, 1, "vehicles " .. k .. " blocks after the dispatch")
      expect_eq(a, 0, "aircraft " .. k .. " blocks after the dispatch")
    end)
    expect(in_city(), "the city is gone after the dispatch")
    leave_city()
  end)

  case("air_c_dispatch.fire_dispatch_without_station", function()
    if not (port_has("automata") and port_has("map_click")) then
      return skip("port only: the automata counts and the map clicks are the test kernel's")
    end
    if not ring_town() then return end
    frames(10)
    local v0, _, a0 = automata("t0")
    expect_eq(v0, 0, "vehicles before any dispatch")
    expect_eq(a0, 0, "aircraft in a town with no airport")
    call("SetViewTarget", "cell", 32, 28)
    frames(30)
    run_slow(90, "wait")
    local st, cls, ok = dispatch("DispatchFireTool", "dispatch")
    expect_eq(st, 0, "DispatchFireTool")
    expect_eq(cls, "cSC4ViewInputControlDispatch", "the tool the fire dispatch command arms")
    expect_eq(ok, true, "the click is taken")
    local v1, _, a1, w1 = automata("after")
    expect_eq(v1, 0, "a click with no fire station sent an engine")
    expect_eq(a1, 0, "aircraft after the click")
    expect_eq(w1, 0, "boats after the click")
    run_slow(60, "later", function(v, p, a, w, k)
      expect_eq(v, 0, "vehicles " .. k .. " blocks after the click")
    end)
    leave_city()
  end)

  case("air_c_dispatch.police_dispatch_tool", function()
    if not (port_has("automata") and port_has("map_click")) then
      return skip("port only: the automata counts and the map clicks are the test kernel's")
    end
    if not ring_town() then return end
    expect(place_any("police", { { 19, 24, 0 }, { 19, 24, 1 }, { 19, 26, 3 }, { 20, 23, 0 }, { 19, 28, 1 } }, "precinct"),
      "no police precinct accepted west of the block")
    frames(10)
    local v0, _, a0, w0 = automata("t0")
    expect_eq(a0, 0, "aircraft before the dispatch")
    expect_eq(w0, 0, "boats before the dispatch")
    call("SetViewTarget", "cell", 32, 28)
    frames(30)
    run_slow(90, "wait")
    local st, cls, ok = dispatch("DispatchPoliceTool", "dispatch")
    expect_eq(st, 0, "DispatchPoliceTool")
    expect_eq(cls, "cSC4ViewInputControlDispatch", "the tool the police dispatch command arms")
    expect_eq(ok, true, "the click is taken")
    local v1, _, a1, w1 = automata("after")
    expect(v1 >= v0, "the dispatch removed vehicles: " .. v0 .. " -> " .. v1)
    expect_eq(a1, 0, "aircraft after a police dispatch")
    expect_eq(w1, 0, "boats after a police dispatch")
    expect(in_city(), "the city is gone after the dispatch")
    leave_city()
  end)

  case("air_c_dispatch.airport_municipal_exact", function()
    if not (port_has("automata") and port_has("dump")) then return skip("port only: the automata counts and the dump are the test kernel's") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = build_town()
    local f_town = play_funds()
    local _, _, a0 = automata("town")
    expect_eq(a0, 0, "aircraft before the airport")
    local at = try_lot("PZ6x27_AirportMunicipal1", "muni", MUNI_SPOTS)
    if not expect(at ~= nil, "the municipal airport was refused at every site") then return end
    expect_eq(at[1] .. "," .. at[2], "20,12", "the site the municipal airport was accepted at")
    expect_eq(at[5], 45253, "price of the municipal airport")
    expect_eq(f_town - play_funds(), 45253, "funds taken by the municipal airport")
    expect_eq(table.getn(grown(before, dept_table())), 2, "departments the municipal airport adds")
    local _, _, a1 = automata("placed")
    expect_eq(a1, 0, "aircraft the moment the airport is placed")
    -- Bulldozed: the command answers the cost of clearing and charges nothing.
    local f1 = play_funds()
    local st, cost = call("Demolish", at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1, "None")
    frames(2)
    expect_eq(st, 0, "Demolish of the airport")
    expect(type(cost) == "number" and cost > 0 and cost < 45253, "cost answered for clearing the airport: " .. tostring(cost))
    expect_eq(play_funds(), f1, "the demolish command took money")
    expect_eq(count("Building", at[1], at[2], at[1] + at[3] - 1, at[2] + at[4] - 1), 0, "buildings left on the airport lot")
    leave_city()
  end)

  case("air_c_dispatch.airports_side_by_side", function()
    if not (port_has("automata") and port_has("dump")) then return skip("port only: the automata counts and the dump are the test kernel's") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local before = build_town()
    local f_town = play_funds()
    local strip = try_lot("PZ4x16_AirportLandingstrip1", "strip", { { 20, 42, 3 }, { 20, 36, 3 } })
    if not expect(strip ~= nil, "the landing strip was refused at both sites") then return end
    local muni = try_lot("PZ6x27_AirportMunicipal1", "muni", { { 20, 6, 3 }, { 20, 8, 0 } })
    if not expect(muni ~= nil, "the municipal airport was refused beside the strip") then return end
    expect_eq(strip[1] .. "," .. strip[2], "20,42", "the site the landing strip was accepted at")
    expect_eq(muni[1] .. "," .. muni[2], "20,6", "the site the municipal airport was accepted at")
    expect_eq(strip[5], 20272, "price of the landing strip")
    expect_eq(muni[5], 42444, "price of the municipal airport")
    expect_eq(f_town - play_funds(), 20272 + 42444, "funds taken by the two airports")
    expect_eq(table.getn(grown(before, dept_table())), 2, "departments the two airports add")
    local _, _, a = automata("both")
    expect_eq(a, 0, "aircraft the moment the airports are placed")
    leave_city()
  end)

  case("air_c_dispatch.airport_refused_over_zone", function()
    if not (port_has("automata") and port_has("dump")) then return skip("port only: the automata counts and the dump are the test kernel's") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town()
    local f_town = play_funds()
    local at, st = try_lot("PZ4x16_AirportLandingstrip1", "strip", { { 12, 20, 0 }, { 12, 20, 3 } })
    expect_eq(at, nil, "the landing strip was accepted on a residential zone")
    expect_eq(st, 2, "answer for a site taken by a zone")
    expect_eq(play_funds(), f_town, "a refused site charged money")
    expect_eq(count("Building", 12, 20, 29, 25), 0, "buildings on the refused site")
    local _, _, a = automata("refused")
    expect_eq(a, 0, "aircraft in a town whose airport was refused")
    leave_city()
  end)
end)
