-- scenarios/regress/econ_20_full_mayor_lifecycle.lua: one player session from the region to the region and back.
-- Found a new tile (with the God-tab brushes when the sc4test UI entries exist: a hill and a maple grove away from
-- the town), build the starter grid, grow two months, add water, school, clinic, fire station and police, set the
-- taxes and enact two ordinances, take a bond, cycle the data views, SaveCity, QuitCity, load the city again and
-- simulate two more months. After the reload the date and the funds are what they were at the save. (The original
-- has no early repayment of a bond: the loan stays on the books.)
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


use("terrain")

local CITY = "Lifecycle"

--- play_open_city with the player's answer to the edge mismatch question: the sculpted hill changed the tile's
--- edges, so the reopened city asks (cSTEEdgeReconcileInformMismatch, the modal 0x6a4d0a59, shown with popups on)
--- whether to reconcile them with the neighbours. Nothing else ends that modal, so it is answered here (as the
--- mega_* scenarios and TERR.found do), then the city is left paused.
local function open_city_answering(region, city)
  if not open_region(region) then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(city, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  local n = 0
  while n < 4 and port_has("ui_find") and sc4test.ui_find("0x6a4d0a59") do
    if not sc4test.click("0x6a4d0a71") then sc4test.click("0x6a4d0a6b") end
    frames(10)
    n = n + 1
  end
  call("SetPopupModalDialogsEnabled", false)
  frames(5)
  return true
end

main(function()
  case("regress.econ_20_full_mayor_lifecycle", function()
    -- 1. Found the tile, sculpt and plant first (player input), else the plain command route.
    if port_has("click") and port_has("click_item") then
      if not open_region("Timbuktu") then return end
      if not TERR.new_tile("Timbuktu", "small") then return end
      TERR.brush("hill", 44, 44, 52, 52, 12)
      TERR.brush("maple", 50, 8, 58, 16, 12)
      TERR.found(CITY)
      value("city.size", tostring(city_size()))
    else
      if not play_new_city("Timbuktu", "small") then return end
      call("SetCityName", CITY)
    end
    PLAY.speed = argval("speed", "fast")
    PLAY.debt = nil
    -- 2. The starter grid, two months.
    town(true)
    snapshot("m00")
    month("m01")
    month("m02")
    -- 3. Water, civics, taxes, ordinances, a bond.
    PLAY.stage = "grow"
    step_net("Pipe", 17, 6, 17, 40, "pipe")
    step_lot("tower", 18, 6, 0, "tower")
    civics({ school = true, clinic = true, fire = true, police = true })
    local i = 0
    while i <= 11 do
      port("set_tax", i, 10)
      i = i + 1
    end
    local ids = {}
    local names = { "Neighborhood Watch", "Smoke Detectors" }
    local n = 1
    while names[n] do
      local e = 1
      while SC4ORDINANCES[e] do
        if string.find(string.lower(SC4ORDINANCES[e][1]), string.lower(names[n]), 1, true) then
          table.insert(ids, tonumber(SC4ORDINANCES[e][2], 16))
        end
        e = e + 1
      end
      n = n + 1
    end
    step_ordinances(ids, true, "ordinance")
    local ok, borrowed = port("bond", 10000)
    value("bond", tostring(ok) .. " " .. tostring(borrowed))
    local s3 = month("m03")
    -- 4. The data views, while the sim runs.
    if port_has("click") then
      call("SimSpeedFast")
      tap(UIR.TAB.views)
      frames(5)
      if ui_visible("0x99887755") then
        tap("0x99887755")
        frames(5)
      end
      local id = 20481
      while id <= 20497 do
        local t = string.format("0x%08x", id)
        if ui_visible(t) then
          tap(t)
          frames(4)
        end
        id = id + 1
      end
      tap("0x0a32cac3")
      tap("0xea2871d9")
      tap("0xea2871e9")
      tap(UIR.TAB.mayor)
      frames(5)
      call("SimSpeedPause")
    end
    -- 5. Save, quit, load again.
    local pre = snapshot("pre_save")
    local f_save = port("funds")
    local y0, mo0, d0 = sim_date()
    expect_eq(call("SaveCity"), 0, "SaveCity")
    frames(10)
    if not leave_city() then return end
    expect(in_region(), "no region screen after QuitCity")
    if not open_city_answering("Timbuktu", CITY) then return end
    PLAY.speed = argval("speed", "fast")
    local post = snapshot("post_load")
    local f_load = port("funds")
    local y1, mo1, d1 = sim_date()
    if f_save ~= nil and f_load ~= nil then expect_eq(f_load, f_save, "funds after the reload") end
    if y0 ~= nil and y1 ~= nil then
      expect_eq(y1 * 372 + mo1 * 31 + d1, y0 * 372 + mo0 * 31 + d0, "the date after the reload")
    end
    if pre and post then expect_eq(snapnum(post, "pop"), snapnum(pre, "pop"), "population after the reload") end
    -- 6. Two more months on the reloaded city.
    month("m04")
    local last = month("m05")
    if last then
      value("pop.end", snapnum(last, "pop"))
      expect(snapnum(last, "pop") >= 0, "negative population")
    end
    close_city()
  end)
end)
finish()
