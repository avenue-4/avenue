-- scenarios/diff/b0547_neighbor_deals.lua (B0547): one neighbour pair in Timbuktu, with six months of the exporting
-- city's neighbour state (the runner's scenarios/evidence/original-neighbors/neighbor_deals.lua). new_city("small")
-- founds (0,6), (6,0), (1,6) in that order, so A = (0,6) and B = (1,6) share A's east edge / B's west edge.
--   A: a coal plant, a road and a power line onto its east edge (z 32 and 36), residential and industrial zones
--     reaching the power line; 2 months; saved.
--   filler (6,0): founded and saved, so the next new tile is B.
--   B: a road and a power line onto its west border cells and their neighbour connections (tie_create_connection:
--     CreateConnection, what the network tool does after the dialog's yes), residential zones, a water tower;
--     1 month; saved.
--   A reopened by name with popups on for the load (the edge reconciliation makes the symmetric connections), the
--     neighbour budget window's ProposeDeals and a pick of the first proposition (tie_deals_accept), then 6 months:
--     each month the neighbour state (tie_neighbors: connections, connected cities, deals, deal income/expense) and
--     a snapshot (its demand lines carry the export supply rows 0x12010/0x12020/0x12030).
-- The probes write their lines to the file `nbout:<path>` (default neighbors.txt; on the port, next to the result
-- file). On the port, that file must equal the original's line for line (evidence run1.neighbors.txt, the same in
-- both original runs) and the values the original's recording (original-snapshots/b0547.neighbor_deals.txt).
-- tie_create_connection's `create=` part is left out of the values: the original's is an undefined byte.
-- Run: tools/sc4diff.py scenarios/diff/b0547_neighbor_deals.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local IS_PORT = sc4test ~= nil and sc4test.binary == "port"
local OUT = argval("nbout", nil)
if not OUT then
  if IS_PORT then OUT = SC4L.result_path .. ".neighbors.txt" else OUT = "neighbors.txt" end
end
local EVIDENCE = SC4L.dir .. "/../evidence/original-neighbors/run1.neighbors.txt"

local function nb(tag)
  value("nb." .. tag, port("tie_neighbors", OUT, tag))
end

--- tie_create_connection's answer without its `create=` part.
local function connection(t, x, z, side)
  local r = port("tie_create_connection", t, x, z, side)
  if r == nil then return nil end
  local s = string.gsub(r, "^create=%S+ ", "")
  return s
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

local function read_lines(path)
  local f = io.open(path, "r")
  if not f then return nil end
  local t = {}
  for line in f:lines() do table.insert(t, line) end
  f:close()
  return t
end

--- On the port: the probes' file against the original's, line for line.
local function compare_neighbors()
  local got, want = read_lines(OUT), read_lines(EVIDENCE)
  if not expect(got ~= nil and want ~= nil, "readable " .. OUT .. " and " .. EVIDENCE) then return end
  local i, n = 1, math.max(table.getn(got), table.getn(want))
  while i <= n do
    if not expect_eq(got[i], want[i], "neighbors.txt line " .. i) then return end
    i = i + 1
  end
end

main(function()
  case("b0547.neighbor_deals", function()
    if IS_PORT and os.remove then os.remove(OUT) end
    -- A
    if not play_new_city("Timbuktu", "small") then return end
    call("SetCityName", "NeighA")
    port("deposit", 1000000)
    nb("A.found")
    step_lot("coal", 52, 20, 0, "A.coal")
    step_net("Road", 30, 32, 63, 32, "A.road")
    step_net("PowerLine", 53, 24, 53, 36, "A.pline")
    step_net("PowerLine", 54, 36, 63, 36, "A.pline_edge")
    step_zone(1, 30, 33, 52, 38, "A.res")
    step_zone(8, 30, 26, 52, 31, "A.ind")
    advance_month()
    advance_month()
    nb("A.m2")
    value("A.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    -- filler
    if not found_next("NeighFill") then return end
    value("fill.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    -- B
    if not found_next("NeighB") then return end
    port("deposit", 1000000)
    nb("B.found")
    step_net("Road", 0, 32, 25, 32, "B.road")
    value("B.conn_road", connection(2, -1, 32, 0))
    nb("B.after_road")
    step_net("PowerLine", 0, 36, 10, 36, "B.pline")
    value("B.conn_power", connection(4, -1, 36, 0))
    nb("B.after_power")
    step_zone(1, 5, 33, 25, 40, "B.res")
    step_lot("tower", 26, 30, 0, "B.tower")
    advance_month()
    nb("B.m1")
    value("B.save", call("SaveCity"))
    frames(5)
    if not leave_city() then return end
    -- A again, by name, popups on for the load, then the proposals, the first one accepted, and 6 months.
    if not play_open_city("Timbuktu", "NeighA") then return end
    nb("A.reopen")
    snapshot("m00")
    value("A.accept", port("tie_deals_accept", OUT, "A.accept", 1, 1))
    nb("A.after_accept")
    local m = 1
    while m <= 6 do
      advance_month()
      nb("A.m" .. m)
      snapshot("m" .. m)
      m = m + 1
    end
    leave_city()
    if IS_PORT then
      compare_neighbors()
      local n = compare_original()
      expect(n == 0, "the original's recording: " .. tostring(n) .. " values differ")
    end
  end)
end)
