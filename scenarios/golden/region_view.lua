-- scenarios/golden/region_view.lua: the region screen in the original and in the port
-- (tools/sc4golden.py). The shipped region London once it is up ("region": the screen's own UI,
-- B0347), then the mouse over a city tile ("region_hover": the yellow tile outline and the
-- signpost bubble of cSC4WinRegionView::SelectCity 0x10075dd66 / UpdateSignpost 0x10075b7a6,
-- B0022), then a click there ("region_click"). Arguments: those of the prelude, plus hx:<x>
-- hy:<y> (the hover point; default (800, 400), London's land in both runs). Last, the tutorial
-- region Timbuktu as it comes up ("tutorial": the tutorial signpost and arrow).
--
-- The cursor is centred (512, 384) before the region opens and before each shot that is not a
-- hover. The original's Mac build is always full screen (it ignores -w) and its cursor starts at
-- (0, 0), so it edge-scrolls the region view to the top-left; the port's test kernel runs
-- windowed and never does. Keeping the cursor off the screen edges makes both sides hold the
-- same view position.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

-- The cursor on the screen's centre, away from every scroll edge.
local function centre_cursor()
  sc4test.mouse(512, 384)
  frames(2)
end

main(function()
  case("golden.region_view", function()
    centre_cursor()
    if not open_region("London") then return end
    centre_cursor()
    frames(30)
    value("shot", port("shot", "region"))
    frames(2)
    local hx, hy = argnum("hx", 800), argnum("hy", 400)
    port("mouse", hx - 20, hy - 20)
    frames(5)
    port("mouse", hx, hy)
    frames(30)
    value("shot2", port("shot", "region_hover"))
    frames(2)
    port("drag", hx, hy, hx, hy, "left", 1)
    frames(30)
    -- cSC4WinRegionScreen::GZOnMouseDownL (0x1002377b2): SetSignpostType(.., 173349968) and
    -- UpdateSignpost (0x10075b7a6) make the selected tile's signpost, window id 0x0a551c50.
    expect(port("ui_find", 173349968) ~= nil, "a click on a tile shows its signpost 0x0a551c50")
    value("shot3", port("shot", "region_click"))
    frames(2)
  end)
  case("golden.region_tutorial", function()
    -- The tutorial region at rest: UpdateSignpost (0x10075b7a6) gives the next active tutorial's
    -- city the tutorial signpost (instance -900492477, window id 173349971) and the tutorial
    -- arrow, with no click (the start screen of B0347).
    centre_cursor()
    if not open_region("Timbuktu") then return end
    centre_cursor()
    frames(30)
    value("shot", port("shot", "tutorial"))
    frames(2)
    expect(port("ui_find", 173349971) ~= nil, "the tutorial region shows the tutorial signpost 173349971")
  end)
end)
