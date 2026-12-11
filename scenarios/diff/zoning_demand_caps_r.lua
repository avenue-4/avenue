-- scenarios/diff/zoning_demand_caps_r.lua: only residential (all three densities, large) and no jobs: R demand is capped by the missing industry/commerce; 12 months.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_demand_caps_r.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "diff.zoning.demand_caps_r" })

zn_run("demand_caps_r", { months = 12, stages = {
  { name = "zones", at = 0, run = function()
    zn_zone("R1", 1, 12, 6, 15, 14)
    zn_zone("R2", 2, 12, 15, 15, 26)
    zn_zone("R3", 3, 12, 27, 15, 40)
    zn_zone("R1w", 1, 7, 6, 10, 40)
  end },
} })
