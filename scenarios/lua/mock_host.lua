-- scenarios/lua/mock_host.lua: a stand-in for the game's script server, for checking scenario and
-- prelude logic with a stock Lua 5.0 interpreter (no game involved). Not part of any scenario.
--
--   lua mock_host.lua <scenario.lua> [key:value ...]
--
-- It builds `arg` the way ScriptArgSetupThreadArguments does ({ [0]=path, key=value, [i]=token,
-- count=N+1 }), runs the scenario as a coroutine resumed once per "frame" (OnTick), and fakes a
-- few commands with a crude state machine: region screen -> LoadCity -> city -> QuitCity. Placed
-- things are remembered as boxes, so GetOccupantCount and Demolish roughly agree. Its answers
-- are invented; they only exercise the scripts' control flow.

local script = arg[1]
if not script then
  io.stderr:write("usage: lua mock_host.lua <scenario.lua> [key:value ...]\n")
  os.exit(2)
end

local game_arg = { [0] = script }
local n = 2
while arg[n] do
  local tok = arg[n]
  local s = string.gsub(tok, "^[-/]+", "")
  local c = string.find(s, ":", 1, true)
  if c then game_arg[string.sub(s, 1, c - 1)] = string.sub(s, c + 1) else game_arg[s] = true end
  game_arg[n - 1] = tok
  n = n + 1
end
game_arg.count = n - 1

local M = { frame = 0, state = 0, pending = nil, paused = false, day = 1000, things = {}, popups = true }
local REGION = { "LoadRegion", "LoadCity", "QuitGame", "Cancel" }
local CITY = {
  "QuitCity", "SaveCity", "SimSpeedPause", "SimSpeedSlow", "SimSpeedMedium", "SimSpeedFast",
  "SetCityName", "GetCityName", "SetCityEstablished", "GetCitySize", "Cancel",
}

sc4app = {}
local always = {}

local function ok0() return 0 end

local function register(list, on)
  local i = 1
  while list[i] do
    local name = list[i]
    if on then sc4app[name] = always[name] or ok0 else sc4app[name] = nil end
    i = i + 1
  end
end

local function goto_state(s)
  if s == 1 then register(CITY, false); register(REGION, true) end
  if s == 2 then register(REGION, false); register(CITY, true) end
  M.state = s
end

local function overlaps(t, x1, z1, x2, z2)
  return t.x1 <= x2 and x1 <= t.x2 and t.z1 <= z2 and z1 <= t.z2
end

local function add_thing(kind, x1, z1, x2, z2)
  if x1 > x2 then x1, x2 = x2, x1 end
  if z1 > z2 then z1, z2 = z2, z1 end
  table.insert(M.things, { kind = kind, x1 = x1, z1 = z1, x2 = x2, z2 = z2 })
end

always.LoadRegion = function(name) M.pending = { at = M.frame + 3, state = 1 }; register(REGION, false); return 0 end
always.LoadCity = function(name, size, est)
  if name == "Nowhere" then return 2 end
  M.pending = { at = M.frame + 10, state = 2 }
  M.things = {}
  return 0, (name ~= "" and name) or "New City"
end
always.QuitCity = function() M.pending = { at = M.frame + 5, state = 1 }; return 0 end
-- SimSpeedPause toggles the pause, as the game's does; a speed resumes.
always.SimSpeedPause = function() M.paused = not M.paused; return 0 end
always.SimSpeedSlow = function() M.paused = false; return 0 end
always.SimSpeedMedium = function() M.paused = false; return 0 end
always.SimSpeedFast = function() M.paused = false; return 0 end
always.GetCitySize = function() return 0, 64, 64 end
always.GetAppState = function() return 0, M.state end
always.SetPopupModalDialogsEnabled = function(b) M.popups = b; return 0 end
always.GetSimulationDate = function(...)
  local r = {}
  local i = 1
  while i <= arg.n do
    local f = arg[i]
    if f == "number" then table.insert(r, M.day)
    elseif f == "year" then table.insert(r, 2000 + math.floor(M.day / 360))
    elseif f == "month" then table.insert(r, 1 + math.mod(math.floor(M.day / 30), 12))
    elseif f == "day of month" then table.insert(r, 1 + math.mod(M.day, 30))
    else break end
    i = i + 1
  end
  return 0, unpack(r)
end
always.PlaceNetwork = function(net, x1, z1, x2, z2, drag)
  if M.state ~= 2 then return 2 end
  if drag then return 2 end
  add_thing("Network", x1, z1, x2, z2)
  return 0
end
always.PlaceZone = function(zone, x1, z1, x2, z2)
  if M.state ~= 2 then return 2 end
  if zone == 14 then return 2 end
  return 0, (x2 - x1 + 1) * (z2 - z1 + 1) * 10
end
always.PlaceLot = function(id, x, z)
  if M.state ~= 2 then return 2 end
  add_thing("Building", x, z, x + 3, z + 3)
  return 0
end
always.Demolish = function(x1, z1, x2, z2)
  local keep, cost = {}, 0
  local i = 1
  while M.things[i] do
    local t = M.things[i]
    if overlaps(t, x1, z1, x2, z2) then cost = cost + 5 else table.insert(keep, t) end
    i = i + 1
  end
  M.things = keep
  return 0, cost
end
always.GetOccupantCount = function(...)
  local kinds, box = {}, nil
  local i = 1
  while i <= arg.n do
    local s = arg[i]
    local _, _, a, b, c, d = string.find(s, "^Rect:(%-?%d+) (%-?%d+) (%-?%d+) (%-?%d+) $")
    if a then box = { tonumber(a) / 16, tonumber(b) / 16, tonumber(c) / 16 - 1, tonumber(d) / 16 - 1 }
    else kinds[s] = true end
    i = i + 1
  end
  local n = 0
  i = 1
  while M.things[i] do
    local t = M.things[i]
    if kinds[t.kind] and (box == nil or overlaps(t, box[1], box[2], box[3], box[4])) then n = n + 1 end
    i = i + 1
  end
  return 0, n
end
always.GZWinIsWindowPresent = function() return 2 end
always.GZWinClickButton = function() return 2 end

for name, f in pairs(always) do
  local keep = false
  local i = 1
  while REGION[i] do if REGION[i] == name then keep = true end i = i + 1 end
  i = 1
  while CITY[i] do if CITY[i] == name then keep = true end i = i + 1 end
  if not keep then sc4app[name] = f end
end
sc4app.PlaceNetwork, sc4app.PlaceZone, sc4app.PlaceLot = always.PlaceNetwork, always.PlaceZone, always.PlaceLot
sc4app.Demolish, sc4app.GetOccupantCount = always.Demolish, always.GetOccupantCount
-- Tool selectors (any `...Tool` name) answer 0 while a city is open.
setmetatable(sc4app, { __index = function(t, k)
  if M.state == 2 and type(k) == "string" and string.find(k, "Tool$") then return ok0 end
  return nil
end })

-- Wall-clock time follows the frames (60 per second), so the prelude's timeouts are frame counts.
os.time = function() return math.floor(M.frame / 60) end

arg = game_arg
local chunk, err = loadfile(script)
if not chunk then
  io.stderr:write(err, "\n")
  os.exit(3)
end
local co = coroutine.create(chunk)
local max_frames = tonumber(game_arg.frames) or 200000
while M.frame < max_frames do
  local ok, e = coroutine.resume(co)
  if not ok then
    io.stderr:write("script error: ", tostring(e), "\n")
    os.exit(4)
  end
  if coroutine.status(co) == "dead" then break end
  M.frame = M.frame + 1
  if M.state == 0 and M.frame >= 5 then goto_state(1) end
  if M.pending and M.frame >= M.pending.at then
    goto_state(M.pending.state)
    M.pending = nil
  end
  if M.state == 2 and not M.paused and math.mod(M.frame, 2) == 0 then M.day = M.day + 1 end
end
io.stderr:write("mock: script ended at frame ", M.frame, "\n")
