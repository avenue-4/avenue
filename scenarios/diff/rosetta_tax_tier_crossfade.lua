-- scenarios/diff/rosetta_tax_tier_crossfade.lua: the twelve tax rates by wealth tier, moved in opposite directions
--   inside one zone family, so each tier's demand and the tax income answer a rate that differs from its siblings.
--   readback_distinct_rates: every rate set to its own value (index i gets 3 + i percent) while paused, all twelve
--     read back at once (a swapped index shows as a wrong value), one month, read back again, then all reset to 9;
--   residential_tiers_opposite: R$ 15 / R$$ 9 / R$$$ 3 for three months, then R$ 3 / R$$$ 15 for three more;
--   commercial_tiers_tilt: services Cs$ 3 / Cs$$ 9 / Cs$$$ 15 and offices Co$$ 15 / Co$$$ 3, flipped at month 3;
--   industrial_tiers_tilt: IR 15 / ID 3 / IM 9 / IHT 15, then ID 15 and IHT 3 at month 3;
--   one_point_steps: every rate raised by one point a month from 7 to 12, the demand curve near the default rate.
--   Each month records the snapshot (dR1..dIHT, tax income, month money, population), the funds and all twelve rates.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_tax_tier_crossfade.lua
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

-- All twelve rates as values; true when every one is readable.
local function rates(tag)
  local i, all = 0, true
  while i <= 11 do
    local r = port("tax", i)
    value(tag .. ".tax." .. TAX_NAMES[i], tostring(r))
    if r == nil then all = false end
    i = i + 1
  end
  return all
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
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

-- Coal plant, road x = 11, residential east of it, commercial and light industry west of it, pipe and tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(4, 7, 16, 10, 26, "zone.C")
  step_zone(8, 7, 30, 10, 44, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- Sets the rates of `t` ({ [index] = rate }), then checks each one reads back as set.
local function set_rates(t, tag)
  step_taxes(t, tag)
  if not port_has("tax") then return end
  local i = 0
  while i <= 11 do
    local want = t[i] or t.all
    if want then expect_eq(port("tax", i), want, tag .. ": tax " .. TAX_NAMES[i] .. " did not read back") end
    i = i + 1
  end
end

main(function()
  case("rosetta_tax_tier_crossfade.readback_distinct_rates", function()
    if not town() then return end
    look("m0")
    local t, i = {}, 0
    while i <= 11 do
      t[i] = 3 + i
      i = i + 1
    end
    set_rates(t, "distinct")
    look("distinct")
    if run_months(1, 1) and port_has("tax") then
      i = 0
      while i <= 11 do
        expect_eq(port("tax", i), 3 + i, "the month changed tax " .. TAX_NAMES[i])
        i = i + 1
      end
    end
    set_rates({ all = 9 }, "reset")
    look("reset")
    leave_city()
  end)

  case("rosetta_tax_tier_crossfade.residential_tiers_opposite", function()
    if not town() then return end
    look("m0")
    set_rates({ [0] = 15, [1] = 9, [2] = 3 }, "poor_taxed")
    if not run_months(1, 3) then return end
    set_rates({ [0] = 3, [1] = 9, [2] = 15 }, "rich_taxed")
    look("flipped")
    run_months(4, 6)
    leave_city()
  end)

  case("rosetta_tax_tier_crossfade.commercial_tiers_tilt", function()
    if not town() then return end
    look("m0")
    set_rates({ [3] = 3, [4] = 9, [5] = 15, [6] = 15, [7] = 3 }, "tilt")
    if not run_months(1, 3) then return end
    set_rates({ [3] = 15, [4] = 9, [5] = 3, [6] = 3, [7] = 15 }, "tilt_back")
    look("flipped")
    run_months(4, 6)
    leave_city()
  end)

  case("rosetta_tax_tier_crossfade.industrial_tiers_tilt", function()
    if not town() then return end
    look("m0")
    set_rates({ [8] = 15, [9] = 3, [10] = 9, [11] = 15 }, "tilt")
    if not run_months(1, 3) then return end
    set_rates({ [9] = 15, [11] = 3 }, "tilt_back")
    look("flipped")
    run_months(4, 6)
    leave_city()
  end)

  case("rosetta_tax_tier_crossfade.one_point_steps", function()
    if not town() then return end
    look("m0")
    local r = 7
    local k = 1
    while k <= 6 do
      set_rates({ all = r }, "step" .. k)
      if not run_months(k, k) then return end
      r = r + 1
      k = k + 1
    end
    leave_city()
  end)
end)
