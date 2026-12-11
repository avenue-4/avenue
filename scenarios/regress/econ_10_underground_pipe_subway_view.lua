-- scenarios/regress/econ_10_underground_pipe_subway_view.lua: the underground layer. The subway tool and the pipe
-- tool (cSC4SubwayCustomView / cSC4PipeCustomView) are switched with the game's own commands (SubwayTool,
-- PipesTool; Cancel and RoadTool leave the view) back and forth, while a subway line (under the roads and zones)
-- and a pipe run are built and a station is plopped. Frames are drawn in every state. A month runs afterwards; the
-- surface must still hold the town's network and buildings.
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("invariants")
use("ui")
use("ui_routes")

-- ---------------------------------------------------------------------------------------------
-- Shared by the econ_* scenarios (copied into each file: a scenario is one self-contained file).
-- The town is the growth layout of diff/growth.lua + diff/e2e_utility_cut.lua, widened:
--   coal plant 9..12 x 2..5; roads x=11 and x=16 (z 6..40); industry x 7..10, residential
--   x 12..15 z 6..22 and commercial x 12..15 z 24..40 (zones conduct power from the plant);
--   a pipe along x=17 with a water tower at 18,6. Civic lots go east of the road x=26.

--- PlaceLot of a catalog lot that is only recorded (a taken site is an answer, not a failure).
--- (x, z) is the lot's top-left cell. Returns the status.
local function try_lot(role, x, z, facing)
  guard()
  facing = facing or 0
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not lot then
    value("lot." .. role, "no catalog lot")
    return nil
  end
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", lot.id, x + math.floor(w / 2), z + math.floor(d / 2), facing, false, false)
  value("lot." .. role .. "." .. x .. "_" .. z, tostring(st))
  frames(2)
  return st
end

--- The starter town (see above); `dry` leaves out the pipe and the tower.
local function town(dry)
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road_w")
  step_net("Road", 16, 6, 16, 40, "road_e")
  step_zone(1, 12, 6, 15, 22, "zone_r")
  step_zone(4, 12, 24, 15, 40, "zone_c")
  step_zone(8, 7, 6, 10, 40, "zone_i")
  if not dry then
    step_net("Pipe", 17, 6, 17, 40, "pipe")
    step_lot("tower", 18, 6, 0, "tower")
  end
end

--- A new small Timbuktu tile with the town on it, paused. opts: debt (no budget guard), dry.
local function open_town(opts)
  opts = opts or {}
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = opts.debt
  PLAY.stage = "build"
  town(opts.dry)
  PLAY.stage = nil
  return true
end

--- One game month (paused again at the end) and its snapshot (nil without the port's dump).
local function month(tag)
  if not advance_month() then
    fail_at(2, "the date did not move in " .. tag)
    return nil
  end
  local s = snapshot(tag)
  if not PLAY.debt then guard() end
  return s
end

--- Every department key of the dump (`dept <key>` records), as numbers.
local function departments()
  local ids = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids end
  local f = io.open(path, "r")
  if not f then return ids end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then table.insert(ids, tonumber(k, 16)) end
  end
  f:close()
  return ids
end

--- true when tax index `i` reads `want` (or when there is no port probe to read it with).
local function tax_near(i, want)
  local got = port("tax", i)
  if got == nil then return true end
  return math.abs(got - want) < 0.05
end

--- Civic lots east of the road x=26 (soft: sites may be taken). Returns how many answered 0.
local function civics(which)
  step_net("Road", 26, 6, 26, 40, "road_civic")
  local plan = {
    { "school", 27, 6 }, { "clinic", 27, 10 }, { "fire", 27, 13 }, { "police", 27, 16 },
    { "hospital", 27, 20 }, { "library", 27, 26 }, { "park", 27, 30 },
  }
  local ok, i = 0, 1
  while plan[i] do
    local p = plan[i]
    if which == nil or which[p[1]] then
      if try_lot(p[1], p[2], p[3]) == 0 then ok = ok + 1 end
    end
    i = i + 1
  end
  value("civics.placed", ok)
  return ok
end

--- Clicks a window by id (port UI entries) when a player could: true when the click went through.
local function tap(target)
  if not port_has("click") then return false end
  if not ui_visible(target) then return false end
  local ok = ui_do("click:" .. target)
  return ok == true
end

--- The end of a case: the port's invariants, then back to the region.
local function close_city()
  check_invariants()
  leave_city()
end


main(function()
  case("regress.econ_10_underground_pipe_subway_view", function()
    if not open_town() then return end
    local net0 = count("Network", 0, 0, 63, 63)
    local bld0 = count("Building", 0, 0, 63, 63)
    local tools = { "SubwayTool", "PipesTool", "Cancel", "RoadTool", "Cancel", "SubwayTool", "Cancel", "PipesTool", "Cancel" }
    local round = 1
    while round <= 2 do
      local t = 1
      while tools[t] do
        local st = call(tools[t])
        value("tool." .. round .. "." .. t .. "." .. tools[t], tostring(st) .. " " .. tostring(port("tool")))
        frames(6)
        if tools[t] == "SubwayTool" and round == 1 then
          step_net("Subway", 8, 28, 24, 28, "subway")
          try_lot("subway_station", 20, 30)
        elseif tools[t] == "PipesTool" and round == 1 then
          step_net("Pipe", 8, 34, 24, 34, "pipe2")
        end
        t = t + 1
      end
      round = round + 1
    end
    month("m01")
    month("m02")
    local net1 = count("Network", 0, 0, 63, 63)
    local bld1 = count("Building", 0, 0, 63, 63)
    value("network", tostring(net0) .. " -> " .. tostring(net1))
    value("building", tostring(bld0) .. " -> " .. tostring(bld1))
    if net0 and net1 then expect(net1 >= net0, "the surface network lost pieces while the underground was edited") end
    if bld0 and bld1 then expect(bld1 >= bld0, "buildings were lost while the underground was edited") end
    close_city()
  end)
end)
finish()
