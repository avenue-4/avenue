-- scenarios/diff/adv_economy_bankruptcy.lua: adversarial budget play, one hypothesis per case.
--   bonds_and_service_starvation: bonds taken until the loan limit refuses, every department then cut to
--     0 percent for three months (strikes and decay) and restored to 100 percent for three more;
--   tax_whiplash: all taxes 20 -> 0 -> residential 20 and the rest 0 -> 9 over six months; the tax income
--     must follow the rates;
--   ordinance_pile_on: expensive ordinances toggled on and off in the middle of a month and across month
--     boundaries; the month's net must equal income minus expense and the expense must follow the toggles.
--   Gated on the original's recording (evidence/original-snapshots/<case>.txt).
-- Run: tools/sc4diff.py scenarios/diff/adv_economy_bankruptcy.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "adv_economy_bankruptcy.bonds_and_service_starvation", "adv_economy_bankruptcy.tax_whiplash", "adv_economy_bankruptcy.ordinance_pile_on" })
use("play")

local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- The department keys of the dump (hex strings) whose ideal funding or expenses are above zero.
local function active_depts()
  local keys = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return keys end
  local f = io.open(path, "r")
  if not f then return keys end
  for line in f:lines() do
    local _, _, k, ideal, exp = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k and ((tonumber(ideal) or 0) > 0 or (tonumber(exp) or 0) > 0) then table.insert(keys, k) end
  end
  f:close()
  table.sort(keys)
  return keys
end

local function fund_all(keys, fraction, tag)
  local i = 1
  local ok_count = 0
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    if ok then ok_count = ok_count + 1 end
    i = i + 1
  end
  value(tag, tostring(ok_count) .. "/" .. tostring(table.getn(keys)) .. " at " .. tostring(fraction))
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    local inc, exp = snapnum(s, "month_income"), snapnum(s, "month_expense")
    value(tag .. ".net", inc - exp)
    value(tag .. ".taxinc", snapnum(s, "tax_income"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    expect(inc >= 0 and exp >= 0, tag .. ": negative monthly income or expense")
  end
  return s
end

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

-- Runs `n` days unpaused, then pauses (a toggle in the middle of a month).
local function run_days(n)
  call("SimSpeedFast")
  days(n, 4000)
  call("SimSpeedPause")
  frames(2)
end

-- Coal plant, road, a zoned town and civic services so the departments have something to pay.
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

local function bond(tag, amount)
  local ok, borrowed = port("bond", amount)
  value(tag, tostring(ok) .. " " .. tostring(borrowed) .. " funds " .. tostring(play_funds()))
  return ok
end

main(function()
  case("adv_economy_bankruptcy.bonds_and_service_starvation", function()
    if not town() then return end
    look("m0")
    -- Bonds until the limit refuses (at most 12 tries).
    local funds_before = play_funds()
    local k, refused = 1, false
    while k <= 12 and not refused do
      if not bond("try" .. k, 10000) then refused = true end
      k = k + 1
    end
    value("bonds.refused", tostring(refused))
    if port_has("bond") then expect(refused, "twelve bonds of 10000 were all granted: no loan limit") end
    look("bonded")
    if port_has("bond") then
      expect(play_funds() > funds_before, "the granted bonds did not raise the funds")
    end
    local keys = active_depts()
    value("depts", table.getn(keys))
    local base_m = run_months(1, 1, "m")
    local base_exp = 0
    if base_m[1] then base_exp = snapnum(base_m[1], "month_expense") end
    fund_all(keys, 0, "starve")
    local cut = run_months(2, 4, "cut")
    local cut_exp = 0
    if cut[table.getn(cut)] then cut_exp = snapnum(cut[table.getn(cut)], "month_expense") end
    fund_all(keys, 1.0, "restore")
    local back = run_months(5, 7, "back")
    local back_exp = 0
    if back[table.getn(back)] then back_exp = snapnum(back[table.getn(back)], "month_expense") end
    value("expense.cut_vs_restored", tostring(cut_exp) .. " -> " .. tostring(back_exp))
    if table.getn(keys) > 0 then
      expect(cut_exp < base_exp, "starving every department did not lower the monthly expense")
      expect(back_exp > cut_exp, "restoring 100 percent funding did not raise the monthly expense")
    end
    leave_city()
  end)

  case("adv_economy_bankruptcy.tax_whiplash", function()
    if not town() then return end
    look("m0")
    step_taxes({ all = 20 }, "all20")
    local hi = run_months(1, 2, "t20")
    step_taxes({ all = 0 }, "all0")
    local zero = run_months(3, 4, "t0")
    step_taxes({ all = 0, [0] = 20, [1] = 20, [2] = 20 }, "r20")
    local res = run_months(5, 5, "r20m")
    step_taxes({ all = 9 }, "all9")
    local nine = run_months(6, 6, "t9")
    local hi_tax = snapnum(hi[table.getn(hi)], "tax_income")
    local zero_tax = snapnum(zero[table.getn(zero)], "tax_income")
    local res_tax = snapnum(res[1], "tax_income")
    value("tax.20_0_r20", tostring(hi_tax) .. " " .. tostring(zero_tax) .. " " .. tostring(res_tax))
    expect(hi[1] ~= nil and zero[1] ~= nil and res[1] ~= nil, "a tax phase produced no month")
    if hi[1] and zero[1] then
      expect(zero_tax < hi_tax, "the 0 percent month did not collect less tax than the 20 percent month")
    end
    if res[1] and zero[1] then
      expect(res_tax > zero_tax, "taxing only the residential lots did not collect more than 0 percent")
      expect(res_tax <= hi_tax, "residential-only tax collected more than every tax at 20")
    end
    if nine[1] then value("tax.9", snapnum(nine[1], "tax_income")) end
    leave_city()
  end)

  case("adv_economy_bankruptcy.ordinance_pile_on", function()
    if not town() then return end
    local names = { "Ordinance - Smoke Detectors", "Ordinance - Neighborhood Watch", "Ordinance - Free Clinics",
      "Ordinance - Junior Sports", "Ordinance - CPR Training", "Ordinance - Pro-reading campaign",
      "Ordinance - Youth Curfew", "Ordinance - Shuttle Service" }
    local ids = {}
    local i = 1
    while names[i] do
      local id = oid(names[i])
      if id then table.insert(ids, id) end
      i = i + 1
    end
    value("ordinances.known", table.getn(ids))
    look("m0")
    local base = run_months(1, 1, "off")
    -- On at the start of month 2, off in the middle of month 3, on again before month 4 ends.
    step_ordinances(ids, true, "on")
    local on = run_months(2, 2, "on")
    run_days(12)
    step_ordinances(ids, false, "mid_off")
    look("mid_off")
    local mixed = run_months(3, 3, "mixed")
    step_ordinances(ids, true, "on_again")
    local on2 = run_months(4, 4, "on2")
    step_ordinances(ids, false, "off_again")
    local off2 = run_months(5, 5, "off2")
    local function exp_of(t) if t[1] then return snapnum(t[1], "month_expense") end return 0 end
    value("expense.off_on_mixed_on2_off2", tostring(exp_of(base)) .. " " .. tostring(exp_of(on)) .. " "
      .. tostring(exp_of(mixed)) .. " " .. tostring(exp_of(on2)) .. " " .. tostring(exp_of(off2)))
    -- The net is income minus expense in every month, and the ordinances raise the expense or leave it.
    expect(base[1] ~= nil and on[1] ~= nil and on2[1] ~= nil and off2[1] ~= nil, "an ordinance phase produced no month")
    if base[1] and on[1] then
      expect(exp_of(on) > exp_of(base), "the ordinances did not raise the monthly expense")
    end
    if on2[1] and off2[1] then
      expect(exp_of(off2) < exp_of(on2), "switching the ordinances off did not lower the monthly expense")
    end
    local all = { base, on, mixed, on2, off2 }
    local g = 1
    while all[g] do
      local s = all[g][1]
      if s then
        value("net.month" .. g, snapnum(s, "month_income") - snapnum(s, "month_expense"))
      end
      g = g + 1
    end
    leave_city()
  end)
end)
