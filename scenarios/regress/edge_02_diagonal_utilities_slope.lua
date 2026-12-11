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

-- scenarios/regress/edge_02_diagonal_utilities_slope.lua: power lines and pipes dragged diagonally across Timbuktu's
-- sloped terrain (zoning_slopes.lua's tile), a plant and zones to use them; saved, left, loaded again. The
-- connectivity (power poles/lines occupant count, powered cells) must survive the reload. A diagonal PlaceNetwork the
-- game refuses is an answer, not a failure: its status is recorded and a staircase of straight pieces follows. The
-- drag route of PlaceNetwork (last argument true) is not used: it sends input events to a target the original never
-- sets, so it crashes the original too.
local function stair(kind, x1, z1, x2, z2, tag)
  local x, z = x1, z1
  local n = 0
  while (x ~= x2 or z ~= z2) and n < 80 do
    local nx, nz = x, z
    if x < x2 then nx = x + 1 elseif x > x2 then nx = x - 1 end
    tr_net(kind, x, z, nx, z, tag .. ".h" .. n)
    x = nx
    if z < z2 then nz = z + 1 elseif z > z2 then nz = z - 1 end
    if nz ~= z then tr_net(kind, x, z, x, nz, tag .. ".v" .. n) end
    z = nz
    n = n + 1
  end
end

main(function()
  case("regress.edge_02_diagonal_utilities_slope", function()
    if not fresh() then return end
    step_lot("coal", 9, 2, 0, "plant")
    tr_net("PowerLine", 13, 3, 50, 40, "diag.power1")
    tr_net("PowerLine", 13, 3, 4, 50, "diag.power2")
    stair("PowerLine", 13, 4, 40, 30, "stair.power")
    tr_net("Pipe", 20, 6, 55, 45, "diag.pipe1")
    stair("Pipe", 20, 8, 45, 50, "stair.pipe")
    step_zone(1, 30, 20, 36, 26, "zoneR")
    step_zone(8, 38, 30, 44, 36, "zoneI")
    frames(5)
    local power0 = count({ "PowerPole", "PowerLine" })
    local net0 = count("Network")
    value("power.before", power0)
    value("network.before", net0)
    local pw0 = port("power", 31, 21)
    value("powered.before", tostring(pw0))
    run(60)
    -- Save, leave, load: the city's own name, as reload_props.lua does.
    local _, name = call("GetCityName")
    name = name or "Playville"
    call("SaveCity")
    frames(10)
    if not leave_city() then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city(name, "any")
    SC4L.settle_frames = settle
    if not got then return end
    call("SimSpeedPause")
    frames(5)
    local power1 = count({ "PowerPole", "PowerLine" })
    local net1 = count("Network")
    value("power.after", power1)
    value("network.after", net1)
    expect_eq(power1, power0, "power line occupants after the reload")
    expect_eq(net1, net0, "network occupants after the reload")
    value("powered.after", tostring(port("power", 31, 21)))
    expect_eq(tostring(port("power", 31, 21)), tostring(pw0), "powered flag of a zone cell after the reload")
    expect_save_reload_same()
    sound("diagonal utilities after reload")
  end)
end)
finish()
