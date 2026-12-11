-- scenarios/golden/show_toolbar_tip.lua: the "Show Toolbar" button of the city view after the UI
-- is minimised, with the cursor on it, in the original and in the port (tools/sc4golden.py).
-- The ToggleUIVisibility command (0x6a935e3f, cSC4View3DWin::ProcessCommand -> MinimizeUI
-- 0x100792b4e) hides the main panel and shows the button +0x290 (cSC4View3DWin::AddGUI: id 67, an
-- image button whose cSLString 0x6a231eaa/0x8a51545d is its tip text, SetTipText +0x118). The
-- button shows only its image; hovering it shows the tip window (B0372). Paused. Shots:
--   tip   the button hovered, its tip up
-- Arguments: those of the prelude.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

main(function()
  case("golden.show_toolbar_tip", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    must("ToggleUIVisibility")
    ui_settle(10)
    if ui_visible("0x0987b48f") then return fail_at(1, "the main panel is still up") end
    -- The button's origin (12, h - 28) of AddGUI; the cursor a few pixels inside its image.
    local x, y = 12, 768 - 28
    sc4test.mouse(x + 5, y + 5)
    ui_settle(4)
    sc4test.mouse(x + 7, y + 7)
    frames(90)
    value("shot_tip", port("shot", "tip"))
    frames(2)
    must("ToggleUIVisibility")
    ui_settle(5)
    leave_city()
  end)
end)
