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

-- scenarios/regress/edge_05_multi_disaster_chain.lua: fire, earthquake and volcano one after the other on the same
-- developed town (diff/disasters.lua's ids: fire 0xa9de8784, volcano 0x1, earthquake 0x2; effect tool click on the
-- centre cell), the city simulated between them. The city survives the chain and the invariants hold.
local CX, CZ = 32, 32
main(function()
  case("regress.edge_05_multi_disaster_chain", function()
    if not fresh() then return end
    town()
    step_net("Road", 25, 25, 40, 25, "road2")
    step_lot("kiosk", 26, 27, 0, "kiosk1")
    step_lot("police", 30, 27, 0, "police")
    step_lot("fire", 34, 27, 0, "fire")
    step_lot("clinic", 38, 27, 0, "clinic")
    value("grow", tostring(advance_month()))
    snapshot("t0")
    call("SetViewTarget", "cell", CX, CZ)
    frames(20)
    local chain = { { "fire", "a9de8784" }, { "earthquake", "00000002" }, { "volcano", "00000001" } }
    local i = 1
    while chain[i] do
      local name = chain[i][1]
      local tool, why = port("invoke_disaster", tonumber(chain[i][2], 16))
      value(name .. ".tool", tostring(tool or why))
      frames(5)
      local ok, cwhy = port("map_click", CX + i, CZ + i, "left")
      value(name .. ".click", tostring(ok or cwhy))
      wait_until(function() return (port("input_pending") or 0) == 0 end, 10, 200)
      call("SimSpeedSlow")
      frames(60)
      call("SimSpeedPause")
      call("Cancel")
      frames(3)
      value(name .. ".buildings", count("Building"))
      value(name .. ".funds", port("funds") or "nil")
      sound("after " .. name)
      i = i + 1
    end
    run(60)
    local s = snapshot("end")
    expect(s ~= nil or not port_has("dump"), "no final dump")
    sound("end of the chain")
  end)
end)
finish()
