-- scenarios/diff/zoning_demand_caps_ci.lua: only commercial and industrial and no residents: C and I demand without workers; 12 months.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_demand_caps_ci.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "diff.zoning.demand_caps_ci" })

zn_run("demand_caps_ci", { months = 12, stages = {
  { name = "zones", at = 0, run = function()
    zn_zone("C1", 4, 12, 6, 15, 14)
    zn_zone("C2", 5, 12, 15, 15, 24)
    zn_zone("C3", 6, 12, 25, 15, 32)
    zn_zone("I8", 8, 7, 6, 10, 20)
    zn_zone("I9", 9, 7, 21, 10, 40)
    zn_zone("AG", 7, 12, 33, 15, 40)
  end },
} })
