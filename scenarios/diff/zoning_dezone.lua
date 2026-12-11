-- scenarios/diff/zoning_dezone.lua: zone R/C/I, let it grow, dezone part of each (some with buildings), rezone over the freed cells and over buildings.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_dezone.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "diff.zoning.dezone" })

zn_run("dezone", { months = 10, stages = {
  { name = "zones", at = 0, run = function()
    zn_zone("I", 8, 7, 6, 10, 40)
    zn_zone("R", 1, 12, 6, 15, 18)
    zn_zone("C", 4, 12, 19, 15, 30)
  end },
  { name = "dezone-empty", at = 1, run = function() step_zone(0, 12, 28, 15, 30, "dezone.C.early") end },
  { name = "dezone-grown", at = 4, run = function()
    step_zone(0, 12, 6, 15, 10, "dezone.R.grown")
    step_zone(0, 7, 30, 10, 40, "dezone.I.grown")
  end },
  { name = "rezone", at = 6, run = function()
    step_zone(3, 12, 6, 15, 10, "rezone.R3")
    step_zone(6, 12, 11, 15, 18, "rezone.R-to-C3.over-buildings")
    step_zone(8, 7, 30, 10, 40, "rezone.I")
  end },
} })
