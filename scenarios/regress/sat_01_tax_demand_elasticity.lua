-- scenarios/regress/sat_01_tax_demand_elasticity.lua: the tax sliders raised and lowered on a grown town; the
-- rates, the tax income, the monthly treasury change and the residential demand must answer.
--   whiplash_income_and_demand: every rate at 20 percent, then 0, then only the residential rates at 20, then every
--     rate at 9 (one or two months each), then the rates the city started with restored;
--   rates_read_back_exact: every one of the twelve rates (R$ R$$ R$$$, Cs$ Cs$$ Cs$$$, Co$$ Co$$$, IR ID IM IHT) set
--     to distinct values and read back, then the starting rates restored.
-- Behaviour: the budget simulator keeps exactly the rate it is given, the tax collected in a month follows the rates
--   in force when the month closes, and the funds change of a month is its tax income minus its expenses.
-- Why: the town and the whole sequence are those of diff/adv_economy_bankruptcy.lua (tax_whiplash); the original game
--   showed 274 and 334 of tax income at 20 percent, 0 at 0, 215 for the homes alone and 150 at 9 percent on it
--   (evidence/original-snapshots/adv_economy_bankruptcy.tax_whiplash.txt), but a month's growth depends on the clock
--   state the run starts from, so the checks below are the relations those numbers obey (zero rates collect nothing,
--   taxed months leave more money than untaxed ones) and the exact rate read-backs, not the amounts.
-- Port only (the funds, the rates and the dump are the test kernel's); in the original the checks that need them are
-- skipped. Run: cargo test --release -p av-test --test scenarios -- regress.sat_01
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Coal plant, road, a zoned town and civic services (the town of diff/adv_economy_bankruptcy.lua).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_zone(4, 12, 45, 15, 50, "zone.C")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  step_net("Road", 17, 16, 17, 44, "road2")
  step_lot("police", 18, 16, 0, "police")
  step_lot("fire", 18, 22, 0, "fire")
  step_lot("school", 18, 28, 0, "school")
  step_lot("clinic", 18, 34, 0, "clinic")
  return true
end

-- A snapshot with the values the checks read.
local function look(tag)
  local s = snapshot(tag)
  if s then
    value(tag .. ".taxinc", snapnum(s, "tax_income"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
  end
  return s
end

-- Months first..last, each one snapshotted as <prefix><k>; returns the snapshots.
local function run_months(first, last, prefix)
  local snaps = {}
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return snaps
    end
    snaps[table.getn(snaps) + 1] = look(prefix .. k)
    k = k + 1
  end
  return snaps
end

-- The twelve rates as a table 0..11.
local function read_rates()
  local r = {}
  local i = 0
  while i <= 11 do
    r[i] = port("tax", i)
    i = i + 1
  end
  return r
end

-- Every one of the twelve rates equals `want[i]` (a table) or `want` (a number).
local function expect_rates(want, what)
  local i = 0
  while i <= 11 do
    local w = want
    if type(want) == "table" then w = want[i] end
    expect_eq(port("tax", i), w, what .. ": rate " .. i)
    i = i + 1
  end
end

local function sum_dr(s)
  return snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3")
end

main(function()
  case("regress.sat_01_tax_demand_elasticity.whiplash_income_and_demand", function()
    if not port_has("tax") then return skip("port only: the rates are read through sc4test.tax") end
    if not town() then return end
    local orig = read_rates()
    value("rate.start.R1", tostring(orig[0]))
    look("m0")
    local f0 = snapnum(PLAY.last, "funds")

    step_taxes({ all = 20 }, "all20")
    expect_rates(20, "all at 20")
    local hi = run_months(1, 2, "t20")
    step_taxes({ all = 0 }, "all0")
    expect_rates(0, "all at 0")
    local zero = run_months(3, 4, "t0")
    step_taxes({ all = 0, [0] = 20, [1] = 20, [2] = 20 }, "r20")
    expect_eq(port("tax", 0), 20, "residential rate")
    expect_eq(port("tax", 3), 0, "commercial rate stays 0")
    expect_eq(port("tax", 8), 0, "industrial rate stays 0")
    local res = run_months(5, 5, "r20m")
    step_taxes({ all = 9 }, "all9")
    expect_rates(9, "all at 9")
    local nine = run_months(6, 6, "t9")
    if not (hi[2] and zero[2] and res[1] and nine[1]) then
      fail_at(1, "a tax phase produced no month")
      return
    end

    -- The tax collected follows the rates in force when the month closes.
    expect(snapnum(hi[1], "tax_income") > 0, "no tax income in the first month at 20 percent")
    expect(snapnum(hi[2], "tax_income") > 0, "no tax income in the second month at 20 percent")
    expect_eq(snapnum(zero[1], "tax_income"), 0, "tax income, first month at 0 percent")
    expect_eq(snapnum(zero[2], "tax_income"), 0, "tax income, second month at 0 percent")
    expect(snapnum(res[1], "tax_income") > 0, "no tax income with the residential rates at 20 percent")
    expect(snapnum(nine[1], "tax_income") > 0, "no tax income with every rate at 9 percent")

    -- The treasury change of a month is its tax income minus its bills: more tax, more money left.
    local d_hi2 = snapnum(hi[2], "funds") - snapnum(hi[1], "funds")
    local d_zero2 = snapnum(zero[2], "funds") - snapnum(zero[1], "funds")
    local d_res = snapnum(res[1], "funds") - snapnum(zero[2], "funds")
    value("delta.hi2_zero2_res", d_hi2 .. " " .. d_zero2 .. " " .. d_res)
    expect(d_zero2 < 0, "a month with no tax income did not cost the treasury money")
    expect(d_hi2 > d_zero2, "the month at 20 percent did not leave more money than the month at 0")
    expect(d_res > d_zero2, "taxing the homes did not leave more money than taxing nothing")
    expect(math.abs(d_zero2 + snapnum(zero[2], "month_expense")) <= 25,
      "a month with no tax income costs " .. d_zero2 .. " but its expenses are " .. snapnum(zero[2], "month_expense"))
    expect(snapnum(zero[2], "funds") < f0, "two months with no tax income left the treasury above its start")

    -- The demand simulator reports a demand for every residential wealth class in every month.
    expect(hi[1].dR1 ~= nil and hi[1].dR2 ~= nil and hi[1].dR3 ~= nil, "no residential demand in the snapshot at 20 percent")
    expect(zero[2].dR1 ~= nil and nine[1].dR1 ~= nil, "no residential demand in the snapshot at 0 or 9 percent")
    value("demand.R.hi2_zero2_nine", sum_dr(hi[2]) .. " " .. sum_dr(zero[2]) .. " " .. sum_dr(nine[1]))

    -- Restoring the starting rates restores them exactly, and the city taxes again.
    local i = 0
    while i <= 11 do
      port("set_tax", i, orig[i])
      i = i + 1
    end
    expect_rates(orig, "starting rates restored")
    local back = run_months(7, 7, "back")
    if back[1] then
      expect(snapnum(back[1], "tax_income") > 0, "no tax income after the starting rates came back")
      expect(snapnum(back[1], "pop") >= snapnum(hi[2], "pop"), "the population fell while the rates were restored")
    end
    leave_city()
  end)

  case("regress.sat_01_tax_demand_elasticity.rates_read_back_exact", function()
    if not port_has("tax") then return skip("port only: the rates are read through sc4test.tax") end
    if not play_new_city("Timbuktu", "small") then return end
    local orig = read_rates()
    -- Twelve distinct rates, one per index.
    local i = 0
    while i <= 11 do
      port("set_tax", i, i + 3)
      i = i + 1
    end
    expect_rates({ [0] = 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14 }, "distinct rates")
    -- Residential, commercial and industrial moved separately: the others keep what they had.
    i = 0
    while i <= 2 do port("set_tax", i, 1) i = i + 1 end
    expect_eq(port("tax", 0), 1, "R$ after the residential cut")
    expect_eq(port("tax", 2), 1, "R$$$ after the residential cut")
    expect_eq(port("tax", 3), 6, "Cs$ after the residential cut")
    expect_eq(port("tax", 8), 11, "IR after the residential cut")
    i = 3
    while i <= 7 do port("set_tax", i, 19) i = i + 1 end
    expect_eq(port("tax", 5), 19, "Cs$$$ after the commercial raise")
    expect_eq(port("tax", 7), 19, "Co$$$ after the commercial raise")
    expect_eq(port("tax", 1), 1, "R$$ untouched by the commercial raise")
    expect_eq(port("tax", 9), 12, "ID untouched by the commercial raise")
    -- Extremes of the slider.
    step_taxes({ all = 0 }, "zero")
    expect_rates(0, "every rate at 0")
    step_taxes({ all = 20 }, "twenty")
    expect_rates(20, "every rate at 20")
    -- Back to what the city started with.
    i = 0
    while i <= 11 do
      port("set_tax", i, orig[i])
      i = i + 1
    end
    expect_rates(orig, "starting rates restored")
    leave_city()
  end)
end)
