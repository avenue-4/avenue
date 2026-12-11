-- scenarios/regress/econ_09_data_views_cycle_all.lua: the data views, as a player taps them while the simulation
-- runs. The Views tab and the data view panel (0x99887755) open, every view button 0x5001..0x5011 of the map view
-- (cSC4WinMapView::DoMessage 0x10034d7ee: power, water, traffic, pollution, garbage, crime, fire, education, health,
-- land value, desirability, zones... the buttons on screen) is tapped twice (on, off) with frames drawn in
-- between, then the panel is closed and the game runs one more month. Nothing may crash; the date keeps moving.
-- Player input only exists through the sc4test UI entries (port, and the original's dylib).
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
  case("regress.econ_09_data_views_cycle_all", function()
    if not port_has("click") then return skip("no sc4test UI entries in this binary") end
    if not open_town() then return end
    month("m01")
    call("SimSpeedFast")
    local d0 = sim_day()
    tap(UIR.TAB.views)
    frames(5)
    if not ui_visible("0x99887755") then
      tap(UIR.TAB.mayor)
      frames(3)
    end
    if ui_visible("0x99887755") then
      tap("0x99887755")
      frames(5)
    end
    local tapped, id = 0, 20481
    while id <= 20497 do
      local t = string.format("0x%08x", id)
      if ui_visible(t) then
        local n = 0
        while n < 2 do
          if tap(t) then tapped = tapped + 1 end
          frames(4)
          n = n + 1
        end
      end
      id = id + 1
    end
    value("buttons.tapped", tapped)
    local closes = { "0x0a32cac3", "0xea2871d9", "0xea2871e9" }
    local c = 1
    while closes[c] do
      tap(closes[c])
      frames(3)
      c = c + 1
    end
    tap(UIR.TAB.mayor)
    frames(5)
    expect(in_city(), "left the city while cycling the data views")
    local d1 = sim_day()
    if d0 and d1 then
      value("days.during", d1 - d0)
      expect(d1 >= d0, "the date went backwards while the data views were cycled")
    end
    call("SimSpeedPause")
    month("m02")
    expect_eq(ui_modal_nest(), 0, "a modal dialog is left open by the data views")
    close_city()
  end)
end)
finish()
