-- scenarios/diff/neigh_a_commute.lua: neighbour links for commuting, one link kind per case.
--   The first case is the full pair (new_city("small") founds (0,6), (6,0), (1,6), so A = (0,6) and B = (1,6)
--   share A's east edge / B's west edge): A with a coal plant, a road and a rail line onto its east edge, a
--   filler city, B with the same road and rail onto its west edge and a neighbour connection for the road;
--   A is reopened by name and read for 2 months (neighbours state and snapshot). The other cases are single
--   cities with their links laid toward an unfounded neighbour (the tile adjacency of the pair is only
--   guaranteed on a fresh region, so the pair runs first): road link, rail link, highway link, a one-way
--   road link, a road that stops one cell short, and no link as the control. Each reads the neighbours
--   state (connections, connected cities) and the snapshot for 2 months.
-- The probes write their lines to the file `nbout:<path>` (default neighbors.txt).
-- Run: tools/sc4diff.py scenarios/diff/neigh_a_commute.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "neigh_a_commute.avenue_link", "neigh_a_commute.highway_link", "neigh_a_commute.no_link", "neigh_a_commute.oneway_link", "neigh_a_commute.pair_road_rail", "neigh_a_commute.rail_link", "neigh_a_commute.road_link", "neigh_a_commute.road_short" })

local IS_PORT = sc4test ~= nil and sc4test.binary == "port"
local OUT = argval("nbout", nil)
if not OUT then
  if IS_PORT then OUT = SC4L.result_path .. ".neighbors.txt" else OUT = "neighbors.txt" end
end

local function nb(tag)
  note("nb." .. tag .. " " .. tostring(port("tie_neighbors", OUT, tag)))
end

--- tie_create_connection answer without its `create=` part (an undefined byte in the original).
local function connection(t, x, z, side)
  local r = port("tie_create_connection", t, x, z, side)
  if r == nil then return nil end
  local s = string.gsub(r, "^create=%S+ ", "")
  return s
end

-- A raw drag: status and occupants are values, a refusal is not a failure.
local function net(kind, x1, z1, x2, z2, tag)
  local st = call("PlaceNetwork", kind == "Monorail" and 9 or kind, x1, z1, x2, z2, false)
  frames(2)
  value("net." .. tag .. ".status", tostring(st))
  value("net." .. tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
end

local function found_next(name)
  if not new_city("small") then return false end
  call("SimSpeedPause")
  call("SetCityName", name)
  if call("SetCityEstablished", true) ~= 0 then return false end
  call("SetPopupModalDialogsEnabled", true)
  frames(60)
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  return true
end

local function months_of(prefix, n)
  local m = 1
  while m <= n do
    advance_month()
    nb(prefix .. ".m" .. m)
    snapshot(prefix .. ".m" .. m)
    m = m + 1
  end
end

-- A single city: a coal plant, water, residential and industrial zones on a road that runs to the east edge,
-- plus whatever `links` lays.
local function single(tag, links)
  if IS_PORT and os.remove then os.remove(OUT) end
  if not play_new_city("Timbuktu", "small") then return end
  call("SetCityName", "Commute_" .. tag)
  port("deposit", 1000000)
  nb(tag .. ".found")
  step_lot("coal", 52, 20, 0, tag .. ".coal")
  step_net("PowerLine", 53, 24, 53, 36, tag .. ".pline")
  step_net("Pipe", 50, 26, 50, 31, tag .. ".pipe")
  step_lot("tower", 49, 24, 0, tag .. ".tower")
  step_zone(1, 30, 33, 52, 38, tag .. ".res")
  step_zone(8, 30, 26, 52, 31, tag .. ".ind")
  if links then links() end
  nb(tag .. ".linked")
  months_of(tag, 2)
  leave_city()
end

main(function()
  case("neigh_a_commute.pair_road_rail", function()
    if IS_PORT and os.remove then os.remove(OUT) end
    if not play_new_city("Timbuktu", "small") then return end
    call("SetCityName", "CommA")
    port("deposit", 1000000)
    step_lot("coal", 52, 20, 0, "A.coal")
    step_net("Road", 30, 32, 63, 32, "A.road")
    step_net("PowerLine", 53, 24, 53, 36, "A.pline")
    step_zone(1, 30, 33, 52, 38, "A.res")
    step_zone(8, 30, 26, 52, 31, "A.ind")
    net("Rail", 30, 42, 63, 42, "A.rail")
    advance_month()
    nb("A.m1")
    value("A.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not found_next("CommFill") then return end
    value("fill.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not found_next("CommB") then return end
    port("deposit", 1000000)
    step_net("Road", 0, 32, 25, 32, "B.road")
    note("B.conn_road " .. tostring(connection(2, -1, 32, 0)))
    net("Rail", 0, 42, 25, 42, "B.rail")
    step_zone(5, 5, 33, 25, 38, "B.com")
    advance_month()
    nb("B.m1")
    value("B.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not play_open_city("Timbuktu", "CommA") then return end
    nb("A.reopen")
    snapshot("A.reopen")
    months_of("A", 2)
    leave_city()
  end)
  case("neigh_a_commute.road_link", function()
    single("road", function()
      step_net("Road", 30, 32, 63, 32, "road")
      note("conn " .. tostring(connection(2, 64, 32, 1)))
    end)
  end)
  case("neigh_a_commute.rail_link", function()
    single("rail", function()
      step_net("Road", 30, 32, 52, 32, "road")
      net("Rail", 30, 42, 63, 42, "rail")
    end)
  end)
  case("neigh_a_commute.highway_link", function()
    single("hwy", function()
      step_net("Road", 30, 32, 52, 32, "road")
      net("Highway", 20, 45, 63, 45, "hwy")
    end)
  end)
  case("neigh_a_commute.oneway_link", function()
    single("oneway", function()
      step_net("Road", 30, 32, 52, 32, "road")
      net("OneWayRoad", 30, 34, 63, 34, "oneway")
    end)
  end)
  case("neigh_a_commute.road_short", function()
    single("short", function()
      step_net("Road", 30, 32, 61, 32, "road")
    end)
  end)
  case("neigh_a_commute.avenue_link", function()
    single("avenue", function()
      step_net("Road", 30, 32, 52, 32, "road")
      net("Avenue", 30, 46, 63, 46, "avenue")
    end)
  end)
  case("neigh_a_commute.no_link", function()
    single("none", function()
      step_net("Road", 30, 32, 52, 32, "road")
    end)
  end)
end)
