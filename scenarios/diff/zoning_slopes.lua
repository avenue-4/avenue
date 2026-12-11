-- scenarios/diff/zoning_slopes.lua: zones laid over the whole tile (Timbuktu's terrain has slopes) fed by a power line from the plant: the developer's reaction to slopes and water edges; both sides must grow the same lots.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_slopes.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")
original_gate({ "diff.zoning.slopes" })

zn_run("slopes", { months = 8, stages = {
  { name = "power", at = 0, run = function()
    step_net("PowerLine", 13, 3, 60, 3, "line")
    step_net("PowerLine", 60, 3, 60, 60, "line2")
    step_net("PowerLine", 3, 3, 8, 3, "line3")
    step_net("PowerLine", 3, 3, 3, 60, "line4")
  end },
  { name = "zones", at = 0, run = function()
    zn_zone("NW", 1, 4, 6, 14, 20)
    zn_zone("NE", 4, 45, 6, 59, 20)
    zn_zone("SW", 8, 4, 40, 14, 59)
    zn_zone("SE", 2, 45, 40, 59, 59)
    zn_zone("mid", 5, 20, 25, 40, 40)
    zn_zone("midI", 9, 20, 45, 40, 59)
    zn_zone("farN", 8, 20, 6, 40, 20)
  end },
} })
