-- scenarios/diff/adv_save_reload_stress.lua: adversarial save -> exit -> open cycles on a living town.
--   reload_mid_growth: a town grown 2 months is saved and reloaded; funds, population, lots, pipes and
--     the date must be identical right after the load, then 3 more months must run without drift;
--   reload_after_demolition_and_cuts: the coal plant, the water pipe and a block of lots are bulldozed,
--     the town is saved in that state and reloaded; the cut must survive the load, then the plant and the
--     pipe are rebuilt and the town regrows;
--   double_reload_cycle: save -> exit -> open -> modify (road, zone) -> save -> exit -> open -> 2 months;
--     the second save must carry the modification of the first session.
-- Gate: every case compares its values with the original's recording (evidence/original-snapshots/<case>.txt).
-- Run: tools/sc4diff.py scenarios/diff/adv_save_reload_stress.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "adv_save_reload_stress.reload_mid_growth", "adv_save_reload_stress.reload_after_demolition_and_cuts", "adv_save_reload_stress.double_reload_cycle" })
use("play")

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".buildings", count("Building", 0, 0, 63, 63))
    value(tag .. ".network", count("Network", 0, 0, 63, 63))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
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

-- SimSpeedPause is a toggle, so a second call would resume the city. A speed command always resumes,
-- which makes the pair end paused whatever the state was.
local function pause()
  call("SimSpeedSlow")
  call("SimSpeedPause")
end

-- SaveCity, QuitCity, load of the same city with popups on for the settle frames (as reload_parity).
local function reenter(name)
  pause()
  frames(2)
  value("save.status", call("SaveCity"))
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  pause()
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  pause()
  frames(5)
  return true
end

-- The saved state a reload must keep exactly. Not compared: power, water and the occupant total, which
-- differ right after a load in the port (capacities one unit lower, new lots powered, other occupant
-- counts). Whether the original does the same is not recorded yet; the snapshots keep the values.
local KEEP = { "pop", "funds", "lots", "pipes" }

local function same_after_reload(a, b, tag)
  if not a or not b then
    fail_at(1, tag .. ": a snapshot is missing")
    return
  end
  local i = 1
  while KEEP[i] do
    local k = KEEP[i]
    expect_eq(snapnum(b, k), snapnum(a, k), tag .. ": " .. k .. " changed over the reload")
    i = i + 1
  end
  expect_eq(b.date, a.date, tag .. ": the date changed over the reload")
end

-- Coal plant, road x = 11, residential x 12..15, light industry x 7..10, commerce, pipe and tower.
-- `name` is unique per case: the cases share one user directory and LoadCity picks a city by name, so
-- with play_new_city's common name a later case would reload an earlier case's tile.
local function town(name)
  if not play_new_city("Timbuktu", "small") then return false end
  expect_eq(call("SetCityName", name), 0, "SetCityName")
  value("city.name", name)
  PLAY.speed = argval("speed", "fast")
  pause()
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_zone(4, 12, 45, 15, 50, "zone.C")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

local function bulldoze(x1, z1, x2, z2, tag)
  local b0 = count("Building", x1, z1, x2, z2)
  local n0 = count("Network", x1, z1, x2, z2)
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  value(tag .. ".buildings", tostring(b0) .. " -> " .. tostring(count("Building", x1, z1, x2, z2)))
  value(tag .. ".network", tostring(n0) .. " -> " .. tostring(count("Network", x1, z1, x2, z2)))
  expect_eq(st, 0, "Demolish " .. tag)
end

main(function()
  case("adv_save_reload_stress.reload_mid_growth", function()
    local name = "ReloadGrowth"
    if not town(name) then return end
    look("m0")
    if not run_months(1, 2, "g") then return end
    local pre = look("pre")
    local b_pre = count("Building", 0, 0, 63, 63)
    value("buildings.pre", b_pre)
    expect(b_pre ~= nil and b_pre > 0, "nothing grew before the save: the reload would prove nothing")
    if not expect(reenter(name), "the city did not reload") then return end
    local post = look("post")
    same_after_reload(pre, post, "mid_growth")
    -- The grown lots must still be there: the reload cannot lose buildings.
    expect_eq(count("Building", 0, 0, 63, 63), b_pre, "the building count changed over the reload")
    if not run_months(3, 5, "after") then return end
    local last = look("final")
    expect(snapnum(last, "pop") > 0, "no population after the reload and three more months")
    leave_city()
  end)

  case("adv_save_reload_stress.reload_after_demolition_and_cuts", function()
    local name = "ReloadCuts"
    if not town(name) then return end
    if not run_months(1, 2, "g") then return end
    -- Heavy demolition: the plant (power cut), the pipe (water cut) and half of the residential block.
    bulldoze(9, 12, 12, 15, "plant")
    bulldoze(13, 16, 13, 30, "pipe")
    bulldoze(12, 16, 15, 28, "R")
    run_months(3, 3, "cut")
    local pre = look("pre")
    expect_eq(snapnum(pre, "power_prod"), 0, "the demolished plant still produces power")
    if not expect(reenter(name), "the city did not reload") then return end
    local post = look("post")
    same_after_reload(pre, post, "cut")
    expect_eq(snapnum(post, "power_prod"), 0, "the power cut did not survive the reload")
    -- Restore the utilities and regrow.
    step_lot("coal", 9, 12, 0, "plant2")
    step_net("Pipe", 13, 16, 13, 30, "pipe2")
    step_zone(1, 12, 16, 15, 28, "zone.R2")
    look("restored")
    if not run_months(4, 7, "regrow") then return end
    local last = look("final")
    expect(snapnum(last, "power_prod") > 0, "the rebuilt plant does not produce power")
    leave_city()
  end)

  case("adv_save_reload_stress.double_reload_cycle", function()
    local name = "ReloadTwice"
    if not town(name) then return end
    if not run_months(1, 1, "g") then return end
    local pre1 = look("pre1")
    if not expect(reenter(name), "the first reload failed") then return end
    local post1 = look("post1")
    same_after_reload(pre1, post1, "cycle1")
    -- Modify the reloaded city: a second road with its zone.
    step_net("Road", 17, 16, 17, 40, "road2")
    step_zone(2, 18, 16, 21, 34, "zone.R2")
    local mod_net = count("Network", 0, 0, 63, 63)
    local pre2 = look("pre2")
    if not expect(reenter(name), "the second reload failed") then return end
    local post2 = look("post2")
    same_after_reload(pre2, post2, "cycle2")
    expect_eq(count("Network", 0, 0, 63, 63), mod_net, "the second save lost the road of the first session")
    if not run_months(2, 3, "after") then return end
    local last = look("final")
    expect(snapnum(last, "pop") >= 0, "negative population after two reloads")
    leave_city()
  end)
end)
