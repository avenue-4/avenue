-- scenarios/diff/tax_brackets.lua: one tax bracket at a time.
--   The budget simulator keeps twelve tax rates (indices 0..11: R$ R$$ R$$$, Cs$ Cs$$ Cs$$$, Co$$ Co$$$,
--   IR ID IM IHT). Each case moves ONE bracket on the same fresh town (the others stay at the default) and
--   watches two months of income, funds and the twelve demand values, so a bracket's effect on its own
--   demand and its own tax income shows up alone.
--   Cases: R$ at 0 / R$$ at 9 / R$$$ at 20 / Cs$$ at 20 / Co$$ at 0 / ID at 20 / IM at 9 / IHT at 0 percent,
--   plus the default rates as the control.
-- Run: tools/sc4diff.py scenarios/diff/tax_brackets.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "tax_brackets.co2_at_0", "tax_brackets.control", "tax_brackets.cs2_at_20", "tax_brackets.id_at_20", "tax_brackets.iht_at_0", "tax_brackets.im_at_9", "tax_brackets.r1_at_0", "tax_brackets.r2_at_9", "tax_brackets.r3_at_20" })

local COAL = tonumber("02000002", 16)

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

-- Sets one bracket (index 0..11) to `rate` percent, then two months of readings.
local function one_bracket(idx, rate, tag)
  if not build_town() then return end
  local rates = {}
  if idx ~= nil then rates[idx] = rate end
  step_taxes(rates, tag .. ".set")
  value(tag .. ".rate.set", port("tax", idx or 0))
  local s0 = snapshot(tag .. ".m0")
  local prev = play_funds()
  value(tag .. ".funds.m0", prev)
  local m = 0
  while m < 2 do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. m)
      break
    end
    m = m + 1
    local s = snapshot(tag .. ".m" .. m)
    local f = play_funds()
    value(tag .. ".funds.m" .. m, f)
    if prev ~= nil and f ~= nil then value(tag .. ".delta.m" .. m, f - prev) end
    prev = f
    if s then
      value(tag .. ".net.m" .. m, snapnum(s, "month_income") - snapnum(s, "month_expense"))
      value(tag .. ".taxinc.m" .. m, snapnum(s, "tax_income"))
      value(tag .. ".dR.m" .. m, snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
      value(tag .. ".dC.m" .. m, snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
      value(tag .. ".dI.m" .. m, snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    end
  end
  value(tag .. ".months", m)
  leave_city()
end

main(function()
  case("tax_brackets.control", function() one_bracket(nil, nil, "t") end)
  case("tax_brackets.r1_at_0", function() one_bracket(0, 0, "t") end)
  case("tax_brackets.r2_at_9", function() one_bracket(1, 9, "t") end)
  case("tax_brackets.r3_at_20", function() one_bracket(2, 20, "t") end)
  case("tax_brackets.cs2_at_20", function() one_bracket(4, 20, "t") end)
  case("tax_brackets.co2_at_0", function() one_bracket(6, 0, "t") end)
  case("tax_brackets.id_at_20", function() one_bracket(9, 20, "t") end)
  case("tax_brackets.im_at_9", function() one_bracket(10, 9, "t") end)
  case("tax_brackets.iht_at_0", function() one_bracket(11, 0, "t") end)
end)
