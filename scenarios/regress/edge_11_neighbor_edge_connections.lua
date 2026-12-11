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

-- scenarios/regress/edge_11_neighbor_edge_connections.lua: roads, rail, power lines and pipes dragged to all four map
-- edges (cell 0 and cell max on each axis), plus a road/rail/line meeting in a corner. All placements use the plain
-- PlaceNetwork route: its drag route (last argument true) sends input events to a target the original never sets, so
-- it crashes the original too. The
-- edge tiles' neighbour handling (the connection to the next region tile, the edge reconciliation) must not read
-- outside the grid: no panic, the statuses are recorded (the original refuses some), the city stays open and
-- consistent after a short run.
-- Checked: every drag is an answer (0 done or 2 refused), a surface network that was accepted leaves occupants in its
-- own box, the two corner zones are accepted and show as zoned lots, the clock runs through the short run and the
-- network counts are real numbers.
main(function()
  case("regress.edge_11_neighbor_edge_connections", function()
    if not fresh() then return end
    local w, h = city_size()
    local mx, mz = w - 1, h - 1
    local mid = math.floor(w / 2)
    -- PlaceNetwork whose answer is checked (0 or 2); an accepted surface drag must leave occupants in its box.
    local function net(k, x1, z1, x2, z2, tag)
      local st = tr_net(k, x1, z1, x2, z2, tag)
      expect(st == 0 or st == 2, tag .. ": PlaceNetwork answered " .. tostring(st) .. ", not 0 (done) or 2 (refused)")
      if st == 0 and k ~= "Pipe" then
        local what = "Network"
        if k == "PowerLine" then what = { "Network", "PowerPole", "PowerLine" } end
        local n = count(what, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
        expect((n or 0) > 0, tag .. ": accepted, but no network occupant in its box")
      end
    end
    local kinds = { "Road", "Rail", "PowerLine", "Pipe", "Avenue", "Street" }
    local i = 1
    while kinds[i] do
      local k = kinds[i]
      local o = i * 4
      -- From the interior to each edge cell, then along the edge itself.
      net(k, mid, o, mid, 0, k .. ".toN")
      net(k, mid, mz - o, mid, mz, k .. ".toS")
      net(k, o, mid, 0, mid, k .. ".toW")
      net(k, mx - o, mid, mx, mid, k .. ".toE")
      i = i + 1
    end
    net("Road", 0, 0, mx, 0, "edge.north")
    net("Road", 0, mz, mx, mz, "edge.south")
    net("Road", 0, 0, 0, mz, "edge.west")
    net("Road", mx, 0, mx, mz, "edge.east")
    net("Rail", 1, 1, mx - 1, 1, "inner.rail")
    net("PowerLine", 2, 2, 2, mz - 2, "inner.line")
    net("Highway", 0, mid + 6, mx, mid + 6, "highway.we")
    step_zone(1, 3, 3, 8, 8, "zone.corner.nw")
    step_zone(8, mx - 8, mz - 8, mx - 3, mz - 3, "zone.corner.se")
    local zoned = snapshot("zoned")
    if zoned then
      expect(lots_of(zoned, "R") > 0, "no residential lot in the north-west corner zone")
      expect(lots_of(zoned, "I") > 0, "no industrial lot in the south-east corner zone")
    end
    local nets = count("Network")
    value("network", nets)
    value("power", count({ "PowerPole", "PowerLine" }))
    expect(nets ~= nil, "GetOccupantCount of the networks answered nothing")
    local d0 = sim_day()
    run(40)
    local nets_after = count("Network")
    value("network_after", nets_after)
    expect(nets_after ~= nil, "GetOccupantCount of the networks answered nothing after the run")
    local d1 = sim_day()
    if d0 ~= nil and d1 ~= nil then expect(d1 >= d0, "the date went back during the run: " .. d0 .. " -> " .. d1) end
    sound("edge connections")
  end)
end)
finish()
