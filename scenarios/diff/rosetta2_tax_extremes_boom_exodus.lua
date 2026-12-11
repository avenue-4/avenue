-- scenarios/diff/rosetta2_tax_extremes_boom_exodus.lua: the tax sliders pushed to their ends, so demand and the tax
--   income answer the largest moves the budget allows instead of the one-point steps around the default rate.
--   zero_tax_boom: every rate at 0 percent from the founding, four months of growth with no tax income;
--   twenty_tax_exodus: two months at the default rates, then every rate at 20 percent for two months;
--   dirty_vs_high_tech_shift: the dirty industry rate (ID) at 20 and the high-tech rate (IHT) at 5 for two months,
--     then swapped (ID 5, IHT 20) for two more; the agriculture and manufacturing rates stay at the default.
--   Each look records the snapshot (dR1..dIHT, tax income, month money, population, lots), the funds, the sums of the
--   R, C and I demands, the buildings per zone and all twelve rates read back (a clamped rate shows as clamped).
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_tax_extremes_boom_exodus.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Tax indices of the budget simulator: R$ R$$ R$$$, Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT.
local TAX_NAMES = { [0] = "R1", "R2", "R3", "Cs1", "Cs2", "Cs3", "Co2", "Co3", "IR", "ID", "IM", "IHT" }

-- All twelve rates as values; every readable rate must lie on the slider (0..20 percent).
local function rates(tag)
  local i = 0
  while i <= 11 do
    local r = port("tax", i)
    value(tag .. ".tax." .. TAX_NAMES[i], tostring(r))
    if type(r) == "number" then expect(r >= 0 and r <= 20, tag .. ": tax " .. TAX_NAMES[i] .. " off the slider: " .. r) end
    i = i + 1
  end
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.C", count("Building", 7, 16, 10, 26))
  value(tag .. ".buildings.I8", count("Building", 7, 30, 10, 37))
  value(tag .. ".buildings.I9", count("Building", 7, 38, 10, 44))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    value(tag .. ".dI.dirty_minus_hightech", snapnum(s, "dID") - snapnum(s, "dIHT"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  rates(tag)
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Coal plant 9..12 x 12..15, road x = 11, residential east of it, shops and two industrial zones (8 on rows
-- 30..37, 9 on rows 38..44) west of it, a pipe under the homes and a tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(4, 7, 16, 10, 26, "zone.C")
  step_zone(8, 7, 30, 10, 37, "zone.I8")
  step_zone(9, 7, 38, 10, 44, "zone.I9")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("rosetta2_tax_extremes_boom_exodus.zero_tax_boom", function()
    if not town() then return end
    step_taxes({ all = 0 }, "zero")
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_tax_extremes_boom_exodus.twenty_tax_exodus", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 2) then return end
    step_taxes({ all = 20 }, "twenty")
    look("taxed")
    if run_months(3, 4) then leave_city() end
  end)

  case("rosetta2_tax_extremes_boom_exodus.dirty_vs_high_tech_shift", function()
    if not town() then return end
    step_taxes({ [9] = 20, [11] = 5 }, "dirty_taxed")
    look("m0")
    if not run_months(1, 2) then return end
    step_taxes({ [9] = 5, [11] = 20 }, "hightech_taxed")
    look("swapped")
    if run_months(3, 4) then leave_city() end
  end)
end)
