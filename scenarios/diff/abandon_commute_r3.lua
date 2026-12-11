-- scenarios/diff/abandon_commute_r3.lua: R$$$ growth and commute/utility abandonment, 9 months of one town.
--   r3_mansion_no_rich_jobs: ResLow beside parks with only Cs and ID jobs (R$$$ wants rich jobs: commute abandonment);
--   r3_mansion_with_rich_jobs: the same town plus Co and IHT zones (R$$$ thrives);
--   r3_water_cut_abandon: watered ResMed/ResHigh, the water tower demolished at month 4;
--   r3_recovery_after_jobs: the road to the Cs zone cut at month 3, restored with Co/IHT jobs at month 6.
--   Each month records funds, net, population, the R/C/I demand sums, the lot census and a full 19-grid snapshot.
-- Run: tools/sc4diff.py scenarios/diff/abandon_commute_r3.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "abandon_commute_r3.r3_mansion_no_rich_jobs", "abandon_commute_r3.r3_mansion_with_rich_jobs", "abandon_commute_r3.r3_recovery_after_jobs", "abandon_commute_r3.r3_water_cut_abandon" })

-- One fixed town: coal plant, a road with the zones along it, a pipe and a water tower.
local function build_town(rich_jobs, dens)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(dens or 1, 12, 6, 15, 17, "zone.R")
  if dens == 3 then step_zone(2, 12, 18, 15, 23, "zone.R2") end
  step_zone(4, 12, 24, 15, 31, "zone.Cs")
  step_zone(8, 7, 6, 10, 28, "zone.ID")
  if rich_jobs then
    step_zone(6, 12, 32, 15, 40, "zone.Co")
    step_zone(9, 7, 29, 10, 40, "zone.IHT")
  end
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  if dens ~= 3 then
    step_lot("park", 12, 18, 0, "park1")
    step_lot("park", 14, 18, 0, "park2")
  end
  return true
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    value(tag .. ".lotsR", lots_of(s, "R"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

-- Months first..last, `at` (a table month -> function) running between months.
local function run_months(first, last, at)
  local k = first
  while k <= last do
    if at and at[k] then at[k]() end
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

local function scenario(rich, dens, last, at)
  if not build_town(rich, dens) then return end
  look("m0")
  run_months(1, last, at)
  leave_city()
end

main(function()
  case("abandon_commute_r3.r3_mansion_no_rich_jobs", function() scenario(false, 1, 9) end)
  case("abandon_commute_r3.r3_mansion_with_rich_jobs", function() scenario(true, 1, 9) end)
  case("abandon_commute_r3.r3_water_cut_abandon", function()
    scenario(false, 3, 8, { [4] = function() step_demolish(17, 6, 17, 6, "demolish.tower") end })
  end)
  case("abandon_commute_r3.r3_recovery_after_jobs", function()
    scenario(false, 1, 9, {
      [3] = function() step_demolish(11, 24, 11, 31, "cut.road") end,
      [6] = function()
        step_net("Road", 11, 24, 11, 31, "restore.road")
        step_zone(6, 12, 32, 15, 40, "zone.Co")
        step_zone(9, 7, 29, 10, 40, "zone.IHT")
      end,
    })
  end)
end)
