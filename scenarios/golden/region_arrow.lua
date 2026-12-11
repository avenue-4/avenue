-- scenarios/golden/region_arrow.lua: the tutorial signpost arrow of the region view while it moves, in
-- the original and in the port (tools/sc4golden.py). The tutorial region Timbuktu shows the tutorial
-- signpost (id 173349971) with the arrow (cSC4WinRegionView::EnableTutorialArrow, UpdateSignpost
-- 0x10075b7a6); the arrow moves on its own from frame to frame, and the screen must repaint the
-- backing store under it every time: no ghost trail of earlier arrow positions (B-region-arrow).
-- Shots, taken at different frame counts so the arrow is at different places:
--   arrow_1 .. arrow_6   six frames apart in odd steps (1, 4, 7, 11, 16, 22 frames after the last)
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local STEPS = { 1, 4, 7, 11, 16, 22 }

main(function()
  case("golden.region_arrow", function()
    if not open_region("Timbuktu") then return end
    frames(30)
    expect(port("ui_find", 173349971) ~= nil, "the tutorial region shows the tutorial signpost 173349971")
    for i = 1, table.getn(STEPS) do
      frames(STEPS[i])
      value("shot_" .. i, port("shot", "arrow_" .. i))
    end
    frames(2)
  end)
end)
