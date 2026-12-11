-- scenarios/diff/tax_b_shocks_shifts.lua: tax shocks and bracket shifts, one hypothesis per case.
--   shock_up_r_m3 / shock_down_r_m3: 9 percent everywhere for three months, then every R rate to 20 / 0
--     percent for three months; shock_up_i_m3: the same jump on the I rates only;
--   progressive_r_tax / regressive_r_tax: R$ R$$ R$$$ at 5/9/15 and at 15/9/5 percent for four months;
--   clean_industry_incentive: ID at 20, IM at 9, IHT at 0 percent for four months;
--   commercial_office_focus: Cs at 15 and Co at 2 percent for four months;
--   flat_zero_all_4m: all twelve rates at 0 percent for four months.
--   Rate indices are those of step_taxes (0..2 R, 3..5 Cs, 6..7 Co, 8..11 IR ID IM IHT). Each month
--   compares funds, net income, tax income and the R, C and I demand sums.
-- Run: tools/sc4diff.py scenarios/diff/tax_b_shocks_shifts.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "tax_b_shocks_shifts.clean_industry_incentive", "tax_b_shocks_shifts.commercial_office_focus", "tax_b_shocks_shifts.flat_zero_all_4m", "tax_b_shocks_shifts.progressive_r_tax", "tax_b_shocks_shifts.regressive_r_tax", "tax_b_shocks_shifts.shock_down_r_m3", "tax_b_shocks_shifts.shock_up_i_m3", "tax_b_shocks_shifts.shock_up_r_m3" })

-- One fixed town: coal plant, a road with R, C and I zones along it, a pipe and a water tower.
local function build_town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 17, "zone.R1")
  step_zone(2, 12, 18, 15, 23, "zone.R2")
  step_zone(4, 12, 24, 15, 31, "zone.Cs")
  step_zone(6, 12, 32, 15, 40, "zone.Co")
  step_zone(8, 7, 6, 10, 28, "zone.ID")
  step_zone(9, 7, 29, 10, 40, "zone.IHT")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".taxinc", snapnum(s, "tax_income"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
  end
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

-- Rates set at the start, then `months` months.
local function steady(rates, months)
  if not build_town() then return end
  step_taxes(rates, "tax")
  look("m0")
  run_months(1, months)
  leave_city()
end

-- 9 percent everywhere for three months, then `rates` for three more.
local function shock(rates)
  if not build_town() then return end
  step_taxes({ all = 9 }, "tax9")
  look("m0")
  if run_months(1, 3) then
    step_taxes(rates, "shock")
    run_months(4, 6)
  end
  leave_city()
end

main(function()
  case("tax_b_shocks_shifts.shock_up_r_m3", function()
    shock({ [0] = 20, [1] = 20, [2] = 20 })
  end)
  case("tax_b_shocks_shifts.shock_down_r_m3", function()
    shock({ [0] = 0, [1] = 0, [2] = 0 })
  end)
  case("tax_b_shocks_shifts.shock_up_i_m3", function()
    shock({ [8] = 20, [9] = 20, [10] = 20, [11] = 20 })
  end)
  case("tax_b_shocks_shifts.progressive_r_tax", function()
    steady({ [0] = 5, [1] = 9, [2] = 15 }, 4)
  end)
  case("tax_b_shocks_shifts.regressive_r_tax", function()
    steady({ [0] = 15, [1] = 9, [2] = 5 }, 4)
  end)
  case("tax_b_shocks_shifts.clean_industry_incentive", function()
    steady({ [9] = 20, [10] = 9, [11] = 0 }, 4)
  end)
  case("tax_b_shocks_shifts.commercial_office_focus", function()
    steady({ [3] = 15, [4] = 15, [5] = 15, [6] = 2, [7] = 2 }, 4)
  end)
  case("tax_b_shocks_shifts.flat_zero_all_4m", function()
    steady({ all = 0 }, 4)
  end)
end)
