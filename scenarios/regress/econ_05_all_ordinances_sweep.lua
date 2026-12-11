-- scenarios/regress/econ_05_all_ordinances_sweep.lua: every ordinance of the game (scenarios/lua/catalog.lua's
-- SC4ORDINANCES, property 0x28ebbc30) that is available in the new city is enacted
-- (cISC4OrdinanceSimulator::SetOrdinanceOn), one month runs, then every one is repealed and must read "off". The
-- month's expense is recorded in the three states (before, all on, all off); the ordinance budget is a monthly
-- cost, so it shows in the month_expense of the dump. Port only: sc4test.ordinance/set_ordinance.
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
  case("regress.econ_05_all_ordinances_sweep", function()
    if not port_has("set_ordinance") then return skip("no sc4test ordinance entries in this binary") end
    if not open_town() then return end
    local base = month("m01")
    local ids, i = {}, 1
    while SC4ORDINANCES[i] do
      local id = tonumber(SC4ORDINANCES[i][2], 16)
      local av = port("ordinance", id)
      value("available." .. SC4ORDINANCES[i][2], av)
      if av == 1 then table.insert(ids, id) end
      i = i + 1
    end
    local n = table.getn(ids)
    value("available.count", n)
    step_ordinances(ids, true, "enact")
    i = 1
    while ids[i] do
      local _, on = port("ordinance", ids[i])
      expect_eq(on, 1, "ordinance " .. string.format("%08x", ids[i]) .. " is not on after SetOrdinanceOn")
      i = i + 1
    end
    local with = month("m02")
    value("expense.base", snapnum(base, "month_expense"))
    value("expense.all_on", snapnum(with, "month_expense"))
    step_ordinances(ids, false, "repeal")
    i = 1
    while ids[i] do
      local _, on = port("ordinance", ids[i])
      expect_eq(on, 0, "ordinance " .. string.format("%08x", ids[i]) .. " is still on after the repeal")
      i = i + 1
    end
    local without = month("m03")
    value("expense.all_off", snapnum(without, "month_expense"))
    expect(snapnum(without, "month_expense") >= 0, "negative expense after the repeal")
    close_city()
  end)
end)
finish()
