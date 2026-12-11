-- scenarios/diff/reload_parity.lua: a town that is saved, left and loaded again must go on as if
-- it had never been saved (the method of hunt_hard_reload). Eight variants of the same town, each
-- looking at every snapshot field and budget row before the save (`pre`), right after the load
-- (`post`) and for two months after:
--   basic: the town after two months.
--   mid_month: saved on day 20 of a month.
--   year_end: saved on December 30th (the town runs from its start date to there).
--   bonds: a 20000 bond issued before the save.
--   ordinances: Smoke Detectors, Neighborhood Watch and Free Clinics on.
--   utility_cut: the coal plant demolished (power cut) before the save.
--   high_taxes: every tax rate at 15.
--   civic: police, fire, school and clinic lots on a second road, the parks department at 50%.
-- The town: a coal plant on 9..12 x 12..15; a road x = 11, z 16..50; residential x 12..15,
-- z 16..44; light industry x 7..10, z 16..40; commerce x 12..15, z 45..50; a pipe x = 13,
-- z 15..44, a water tower at 13,15.
-- Run: tools/sc4diff.py scenarios/diff/reload_parity.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "reload_parity.basic", "reload_parity.bonds", "reload_parity.civic", "reload_parity.high_taxes", "reload_parity.mid_month", "reload_parity.ordinances", "reload_parity.utility_cut", "reload_parity.year_end" })

local PARKS_DEPT = "8a4260a6"

local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".budget", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".budget", "dump unreadable")
    return
  end
  for line in f:lines() do
    local _, _, w, a, b = string.find(line, "^(%a+) (%S+) ?(%S*)")
    if w == "budget" or w == "dept" then
      value(tag .. "." .. w .. "." .. a, line)
    elseif w == "line" then
      value(tag .. ".line." .. a .. "." .. b, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  budget_rows(tag)
  value(tag .. ".funds", play_funds())
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  return s
end

local function run_months(first, last, prefix)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look(prefix .. k)
    k = k + 1
  end
  return true
end

local function stamp(y, m, d)
  return (y * 13 + m) * 32 + d
end

-- Runs fast until the date reaches (y, m, d) or `cap` frames passed, then pauses.
local function run_until(y, m, d, cap)
  call("SimSpeedFast")
  local want = stamp(y, m, d)
  local n = 0
  local reached = false
  while n < cap do
    frames(1)
    n = n + 1
    local cy, cm, cd = sim_date()
    if cy ~= nil and stamp(cy, cm, cd) >= want then
      reached = true
      break
    end
  end
  call("SimSpeedPause")
  frames(2)
  return reached
end

-- SaveCity, QuitCity, LoadCity of the same name with popups on for the settle frames.
local function reenter(name)
  value("save.status", call("SaveCity"))
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  frames(5)
  return true
end

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_zone(4, 12, 45, 15, 50, "zone.C")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  look("m0")
  return true
end

-- The shared tail: save and reload, look, then two months. `reload` is the case's own variant.
local function reload_and_continue()
  local _, name = call("GetCityName")
  name = name or "Playville"
  value("city.name", tostring(name))
  look("pre")
  if not reenter(name) then return end
  look("post")
  run_months(10, 11, "m")
end

local function reload_case(name, before)
  case("reload_parity." .. name, function()
    if not town() then return end
    if before() == false then return end
    reload_and_continue()
    leave_city()
  end)
end

main(function()
  reload_case("basic", function()
    return run_months(1, 2, "g")
  end)
  reload_case("mid_month", function()
    if not run_months(1, 1, "g") then return false end
    local y, m = sim_date()
    value("mid.reached", tostring(run_until(y, m, 20, 6000)))
  end)
  reload_case("year_end", function()
    local y, m = sim_date()
    if y == nil then
      fail_at(1, "no simulation date")
      return false
    end
    -- To December 30th of the start year, or of the next one when December has passed.
    local ty = y
    if m == 12 then ty = y + 1 end
    value("year_end.reached", tostring(run_until(ty, 12, 30, 40000)))
  end)
  reload_case("bonds", function()
    local ok, borrowed = port("bond", 20000)
    value("bond.ok", tostring(ok))
    value("bond.borrowed", tostring(borrowed))
    return run_months(1, 2, "g")
  end)
  reload_case("ordinances", function()
    local ids = {}
    local names = { "Ordinance - Smoke Detectors", "Ordinance - Neighborhood Watch", "Ordinance - Free Clinics" }
    local i = 1
    while names[i] do
      local id = oid(names[i])
      if id then table.insert(ids, id) end
      i = i + 1
    end
    step_ordinances(ids, true, "on")
    return run_months(1, 2, "g")
  end)
  reload_case("utility_cut", function()
    if not run_months(1, 1, "g") then return false end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    return run_months(2, 2, "g")
  end)
  reload_case("high_taxes", function()
    step_taxes({ all = 15 }, "taxes")
    return run_months(1, 2, "g")
  end)
  reload_case("civic", function()
    step_net("Road", 17, 16, 17, 44, "road2")
    step_lot("police", 18, 16, 0, "police")
    step_lot("fire", 18, 20, 0, "fire")
    step_lot("school", 18, 24, 0, "school")
    step_lot("clinic", 18, 30, 0, "clinic")
    step_funding({ tonumber(PARKS_DEPT, 16) }, 0.5, "parks_half")
    return run_months(1, 2, "g")
  end)
end)
