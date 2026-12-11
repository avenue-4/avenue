-- scenarios/diff/net_bridge_tunnel.lua: networks dragged across Timbuktu's terrain (hills, water, valleys).
--   The network tool charges the per-cell cost, a terrain term (corner heights), and bridges or tunnels where
--   the ground drops away or rises too steeply. Each case drags ONE network kind along several full-width rows
--   and records, per drag, the status, the funds taken and the surface occupants of the box; then a snapshot
--   (and, for the tunnel case, the underground Subway network) so the cost/refusal pattern is compared.
--   Cases: Road, Avenue, Highway, GroundHighway, Rail, Monorail, LightRail, Subway (tunnel) and Pipe/PowerLine
--   (underground and surface slopes).
-- Run: tools/sc4diff.py scenarios/diff/net_bridge_tunnel.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "net_bridge_tunnel.road", "net_bridge_tunnel.avenue", "net_bridge_tunnel.highway", "net_bridge_tunnel.ground_highway", "net_bridge_tunnel.rail", "net_bridge_tunnel.monorail", "net_bridge_tunnel.lightrail", "net_bridge_tunnel.subway_tunnel", "net_bridge_tunnel.pipe_slope", "net_bridge_tunnel.powerline_slope" })

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- One straight drag: status, funds taken and the occupants in its box (no expect: a refusal is a value).
local function place(kind, x1, z1, x2, z2, tag)
  local before = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) else value(tag .. ".cost", "no funds") end
  value(tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
end

-- Five full-width rows (east-west) and three full-length columns (north-south) of one kind.
local function sweep(kind, tag)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  port("deposit", 5000000)
  snapshot(tag .. ".start")
  value(tag .. ".funds.start", play_funds())
  local rows = { 6, 18, 30, 42, 56 }
  local i = 1
  while rows[i] do
    place(kind, 2, rows[i], 61, rows[i], tag .. ".row" .. rows[i])
    i = i + 1
  end
  local cols = { 10, 32, 54 }
  i = 1
  while cols[i] do
    place(kind, cols[i], 2, cols[i], 61, tag .. ".col" .. cols[i])
    i = i + 1
  end
  snapshot(tag .. ".built")
  value(tag .. ".funds.built", play_funds())
  leave_city()
end

main(function()
  case("net_bridge_tunnel.road", function() sweep("Road", "road") end)
  case("net_bridge_tunnel.avenue", function() sweep("Avenue", "ave") end)
  case("net_bridge_tunnel.highway", function() sweep("Highway", "hwy") end)
  case("net_bridge_tunnel.ground_highway", function() sweep("GroundHighway", "ghwy") end)
  case("net_bridge_tunnel.rail", function() sweep("Rail", "rail") end)
  case("net_bridge_tunnel.monorail", function() sweep("Monorail", "mono") end)
  case("net_bridge_tunnel.lightrail", function() sweep("LightRail", "lrail") end)
  case("net_bridge_tunnel.subway_tunnel", function() sweep("Subway", "sub") end)
  case("net_bridge_tunnel.pipe_slope", function() sweep("Pipe", "pipe") end)
  case("net_bridge_tunnel.powerline_slope", function() sweep("PowerLine", "pl") end)
end)
