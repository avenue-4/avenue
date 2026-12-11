-- scenarios/diff/zoning_landmarks.lua: civic lots (park, plaza, library, school, museum) among growing R and C zones: land value and desirability effects on what develops.
-- Layout of diff/growth.lua (coal plant 9..12 x 2..5, road x=11 z 6..40; zone numbers of gen/zones.lua:
-- 1..3 R, 4..6 C, 7 agriculture, 8 light I, 9 heavy/high-tech I, 0 dezone). Arguments: the prelude's,
-- months:<n>, stay. Run: tools/sc4diff.py scenarios/diff/zoning_landmarks.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("zoning")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "diff.zoning.landmarks" })

zn_run("landmarks", { months = 12, stages = {
  { name = "zones", at = 0, run = function()
    zn_zone("I", 8, 7, 6, 10, 40)
    zn_zone("R", 1, 12, 6, 15, 20)
    zn_zone("C", 4, 12, 21, 15, 34)
  end },
  { name = "civic", at = 1, run = function()
    step_lot("park", 16, 8, 0, "park")
    step_lot("plaza", 16, 12, 0, "plaza")
    step_lot("library", 16, 22, 0, "library")
    step_lot("school", 16, 26, 0, "school")
    step_lot("Museum", 16, 30, 0, "museum")
  end },
} })
