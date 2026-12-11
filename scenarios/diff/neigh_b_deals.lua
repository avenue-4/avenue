-- scenarios/diff/neigh_b_deals.lua: neighbour deals (power, water, garbage), one deal kind per case.
--   The first case is the full pair (A = (0,6) east edge, B = (1,6) west edge, as in b0547_neighbor_deals):
--   A with a coal plant and a power line onto its east edge, B with the matching power line and a connection,
--   then A is reopened, the budget window's ProposeDeals runs, the first proposition is picked and 2 months
--   are read. The other cases are single cities with the deal's supply laid toward an unfounded neighbour and
--   ProposeDeals / tie_deals_accept run on it (the pair's adjacency is only guaranteed on a fresh region, so
--   it runs first): power surplus, water supply, garbage (landfill and recycling), a deal at the middle and
--   the largest increment of the combo, and a city with nothing to offer as the control.
-- The probes write their lines to the file `nbout:<path>` (default neighbors.txt).
-- Run: tools/sc4diff.py scenarios/diff/neigh_b_deals.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "neigh_b_deals.garbage", "neigh_b_deals.nothing_to_offer", "neigh_b_deals.pair_power", "neigh_b_deals.power_first", "neigh_b_deals.power_max", "neigh_b_deals.power_mid", "neigh_b_deals.propose_only", "neigh_b_deals.water" })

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

-- A single city with `supply` laid, then the proposals and the pick `sel` (nil: only ProposeDeals, no accept).
local function single(tag, supply, sel)
  if IS_PORT and os.remove then os.remove(OUT) end
  if not play_new_city("Timbuktu", "small") then return end
  call("SetCityName", "Deals_" .. tag)
  port("deposit", 1000000)
  step_lot("coal", 52, 20, 0, tag .. ".coal")
  step_net("Road", 30, 32, 63, 32, tag .. ".road")
  step_net("PowerLine", 53, 24, 53, 36, tag .. ".pline")
  step_net("PowerLine", 54, 36, 63, 36, tag .. ".pline_edge")
  step_zone(1, 30, 33, 52, 38, tag .. ".res")
  step_zone(8, 30, 26, 52, 31, tag .. ".ind")
  if supply then supply() end
  advance_month()
  nb(tag .. ".before")
  snapshot(tag .. ".before")
  if sel then
    note(tag .. ".accept" .. " " .. tostring(port("tie_deals_accept", OUT, tag .. ".accept", 1, sel)))
    nb(tag .. ".after_accept")
  else
    note(tag .. ".propose" .. " " .. tostring(port("tie_deals_accept", OUT, tag .. ".propose", 0, 1)))
  end
  months_of(tag, 2)
  leave_city()
end

main(function()
  case("neigh_b_deals.pair_power", function()
    if IS_PORT and os.remove then os.remove(OUT) end
    if not play_new_city("Timbuktu", "small") then return end
    call("SetCityName", "DealA")
    port("deposit", 1000000)
    step_lot("coal", 52, 20, 0, "A.coal")
    step_net("Road", 30, 32, 63, 32, "A.road")
    step_net("PowerLine", 53, 24, 53, 36, "A.pline")
    step_net("PowerLine", 54, 36, 63, 36, "A.pline_edge")
    step_zone(1, 30, 33, 52, 38, "A.res")
    step_zone(8, 30, 26, 52, 31, "A.ind")
    advance_month()
    nb("A.m1")
    value("A.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not found_next("DealFill") then return end
    value("fill.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not found_next("DealB") then return end
    port("deposit", 1000000)
    step_net("Road", 0, 32, 25, 32, "B.road")
    note("B.conn_road " .. tostring(connection(2, -1, 32, 0)))
    step_net("PowerLine", 0, 36, 10, 36, "B.pline")
    note("B.conn_power " .. tostring(connection(4, -1, 36, 0)))
    step_zone(1, 5, 33, 25, 40, "B.res")
    advance_month()
    nb("B.m1")
    value("B.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    if not play_open_city("Timbuktu", "DealA") then return end
    nb("A.reopen")
    snapshot("A.reopen")
    note("A.accept " .. tostring(port("tie_deals_accept", OUT, "A.accept", 1, 1)))
    nb("A.after_accept")
    months_of("A", 2)
    leave_city()
  end)
  case("neigh_b_deals.power_first", function() single("power1", nil, 1) end)
  case("neigh_b_deals.power_mid", function() single("power5", nil, 5) end)
  case("neigh_b_deals.power_max", function() single("power10", nil, 10) end)
  case("neigh_b_deals.propose_only", function() single("propose", nil, nil) end)
  case("neigh_b_deals.water", function()
    single("water", function()
      step_net("Pipe", 50, 26, 63, 26, "water.pipe")
      step_lot("tower", 49, 24, 0, "water.tower")
      step_lot("pump", 49, 27, 0, "water.pump")
    end, 1)
  end)
  case("neigh_b_deals.garbage", function()
    single("garbage", function()
      step_zone(14, 40, 40, 44, 44, "garbage.landfill")
      step_lot("recycling", 46, 40, 0, "garbage.recycling")
    end, 1)
  end)
  case("neigh_b_deals.nothing_to_offer", function()
    if IS_PORT and os.remove then os.remove(OUT) end
    if not play_new_city("Timbuktu", "small") then return end
    call("SetCityName", "Deals_none")
    port("deposit", 1000000)
    step_net("Road", 30, 32, 63, 32, "none.road")
    step_zone(1, 30, 33, 52, 38, "none.res")
    advance_month()
    nb("none.before")
    note("none.propose " .. tostring(port("tie_deals_accept", OUT, "none.propose", 0, 1)))
    months_of("none", 2)
    leave_city()
  end)
end)
