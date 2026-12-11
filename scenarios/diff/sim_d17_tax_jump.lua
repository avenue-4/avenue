-- scenarios/diff/sim_d17_tax_jump.lua: buildings and a tax jump.
-- Residential and industrial demand fall with the tax rate (the demand simulator subtracts a
-- term of the rate above the neutral 7..9 percent), and the lot developer builds only where
-- demand is positive, so a jump in taxes stops new development while existing buildings stay
-- (they leave only through the abandonment rules). Rate indices are those of step_taxes
-- (0..2 R, 3..5 Cs, 6..7 Co, 8..11 industry). Cases compare lot-state and building counts and demand:
--   jump_all: every rate to 20 percent after 4 months of growth at the default rates;
--   jump_residential: only R rates to 20 percent, industry unchanged;
--   cut_all: every rate to 2 percent at the start (growth boost control);
--   jump_then_back: all rates to 20 percent in month 4, back to 9 in month 8.
-- Run: tools/sc4diff.py scenarios/diff/sim_d17_tax_jump.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d17_tax_jump.jump_all",
  "sim_d17_tax_jump.jump_residential",
  "sim_d17_tax_jump.cut_all",
  "sim_d17_tax_jump.jump_then_back",
})

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".lots.R", lots_of(s, "R"))
  value(tag .. ".lots.I", lots_of(s, "I"))
  value(tag .. ".bld.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".bld.I", count("Building", 7, 16, 10, 40))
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

-- Roads, zones and water shared by the cases: road x = 11 from z 16, residential x 12..15 and
-- light industry x 7..10 beside it, a coal plant on the row above, a pipe and tower on the east.
local function city(with_water)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  if with_water then
    step_net("Pipe", 16, 16, 16, 30, "pipe")
    step_lot("tower", 17, 16, 0, "tower")
  end
  return true
end

main(function()
  case("sim_d17_tax_jump.jump_all", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_taxes({ all = 20 }, "tax20")
    run_months(5, 10)
    leave_city()
  end)
  case("sim_d17_tax_jump.jump_residential", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_taxes({ [0] = 20, [1] = 20, [2] = 20 }, "tax20R")
    run_months(5, 10)
    leave_city()
  end)
  case("sim_d17_tax_jump.cut_all", function()
    if not city(true) then return end
    step_taxes({ all = 2 }, "tax2")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d17_tax_jump.jump_then_back", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_taxes({ all = 20 }, "tax20")
    if not run_months(4, 7) then return end
    step_taxes({ all = 9 }, "tax9")
    run_months(8, 11)
    leave_city()
  end)
end)
