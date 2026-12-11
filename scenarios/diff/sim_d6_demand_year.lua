-- Demand and population over a year. The demand simulator refreshes a tax-and-economy modifier for each
-- of its demand values from history figures through a response curve, and recomputes the demand values
-- (dR1..dIHT) as the months pass, so the values here compare the whole loop. Case one leaves the default
-- taxes for 12 months. Case two starts at 20 percent for 4 months, then drops every group to 7 percent
-- for 4 months. Case three does the reverse: 0 percent first, then 12 percent. The cases record how demand
-- and population follow; no direction is asserted.
-- Runs unchanged in the original: tools/sc4diff.py scenarios/diff/sim_d6_demand_year.lua

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({ "sim_d6_demand_year.default", "sim_d6_demand_year.high_then_low", "sim_d6_demand_year.low_then_mid" })

local COAL = tonumber("02000002", 16)

-- One fixed town: a coal plant, a road with residential, commercial and industrial zones along
-- it, a water pipe and a water tower. Nothing else is placed, so only the taxes differ.
local function build_town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  value("plant.status", call("PlaceLot", COAL, 8, 4, 0, false, false))
  frames(5)
  value("road.status", call("PlaceNetwork", "Road", 11, 6, 11, 40, false))
  frames(5)
  local zr, zrc = call("PlaceZone", 1, 12, 6, 15, 23)
  value("zone.R", tostring(zr) .. " " .. tostring(zrc))
  frames(5)
  local zc, zcc = call("PlaceZone", 5, 12, 24, 15, 40)
  value("zone.C", tostring(zc) .. " " .. tostring(zcc))
  frames(5)
  local zi, zic = call("PlaceZone", 8, 7, 6, 10, 40)
  value("zone.I", tostring(zi) .. " " .. tostring(zic))
  frames(5)
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

-- Runs `months` game months with the given rates; every month: snapshot, funds, the month's
-- income and expense, and the demand and population fields (inside the snapshot).
local function run_months(rates, months, tag)
  step_taxes(rates, tag .. ".set")
  snapshot(tag .. ".m0")
  local prev = play_funds()
  local m = 0
  while m < months do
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
      value(tag .. ".dR.m" .. m, snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
      value(tag .. ".dC.m" .. m, snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
      value(tag .. ".dI.m" .. m, snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    end
  end
  value(tag .. ".months", m)
end

main(function()
  case("sim_d6_demand_year.default", function()
    if not build_town() then return end
    run_months({}, 12, "t")
    leave_city()
  end)
  case("sim_d6_demand_year.high_then_low", function()
    if not build_town() then return end
    run_months({ all = 20 }, 4, "a")
    run_months({ all = 7 }, 4, "b")
    leave_city()
  end)
  case("sim_d6_demand_year.low_then_mid", function()
    if not build_town() then return end
    run_months({ all = 0 }, 4, "a")
    run_months({ all = 12 }, 4, "b")
    leave_city()
  end)
end)
