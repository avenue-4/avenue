-- scenarios/diff/zoning_drag_shapes.lua: zone drag shapes: big boxes with the zone tool's own streets, 1-wide strips both ways, an L of two boxes, overlap with another zone type, a zone dragged across a road.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_drag_shapes.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "diff.zoning.drag_shapes" })

zn_run("drag_shapes", { months = 8, stages = {
  { name = "zones", at = 0, run = function()
    zn_zone("I.big", 8, 6, 6, 20, 30)
    zn_zone("R.big", 2, 21, 6, 40, 30)
    zn_zone("C.row", 4, 6, 31, 40, 31)
    zn_zone("C.col", 4, 41, 6, 41, 31)
    zn_zone("R.L1", 1, 44, 6, 56, 9)
    zn_zone("R.L2", 1, 44, 10, 47, 24)
    zn_zone("over", 6, 18, 20, 24, 26)
    zn_zone("one", 1, 50, 40, 50, 40)
    zn_zone("two-by-n", 5, 52, 12, 53, 40)
    zn_zone("max", 9, 1, 44, 62, 62)
  end },
  { name = "across-road", at = 2, run = function()
    step_net("Road", 30, 33, 30, 43, "road2")
    step_zone(1, 28, 33, 33, 43, "zone.across")
    ZN.boxes["across"] = { 28, 33, 33, 43 }
  end },
} })
