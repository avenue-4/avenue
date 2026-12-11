-- scenarios/golden/news_window.lua: the News window of the city view, in the original and in the
-- port (tools/sc4golden.py). The news ticker's expand button opens it; its text pane draws over
-- the window's background bitmap (BODY BACKGROUND sc4://HTML/46a006b0/14416264). The Mayor tab first, so the panel is out.
-- Paused. Shots:
--   news   the window open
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
  case("golden.news_window", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    local ok, why = ui_route_open({ UIR.TAB.mayor })
    if not ok then return fail_at(1, "mayor tab: " .. tostring(why)) end
    frames(10)
    -- The news ticker's expand button (cSC4NewsTickerWinProc ID_EXPAND_BTN_A 0xca2aedcc,
    -- DoWinProcMessage 0x10031c1c0) opens the News window.
    ok, why = ui_do("click:0xca2aedcc")
    if not ok then return fail_at(1, "news window: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    frames(30)
    value("shot_news", port("shot", "news"))
    frames(2)
    leave_city()
  end)
end)
