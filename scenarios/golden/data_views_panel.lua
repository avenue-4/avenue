-- scenarios/golden/data_views_panel.lua: the shipped London/Kensington city seen through some of
-- the mayor panel's data view buttons (PANEL_498 0x99887755, buttons 0x8a2871d6/0x5001...), the way
-- a player clicks them. Shots: view1, view2, view3 (one per button), city (the plain view first).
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

local BUTTONS = { 20481, 20482, 20484 } -- 0x5001, 0x5002, 0x5004

main(function()
  case("golden.data_views_panel", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    value("shot_city", port("shot", "city"))
    frames(2)
    local ok, why = ui_route_open({ UIR.TAB.mayor, "0xe9889775/0x99887755" })
    if not ok then return fail_at(1, "data views panel: " .. tostring(why)) end
    local i = 1
    while BUTTONS[i] do
      local b = string.format("0x8a2871d6/0x%08x", BUTTONS[i])
      local clicked, d = ui_do("click:" .. b)
      if not clicked then return fail_at(1, "click " .. b .. ": " .. tostring(d)) end
      frames(30)
      value("shot_view" .. i, port("shot", "view" .. i))
      frames(2)
      i = i + 1
    end
    ui_do("key:esc")
    leave_city()
  end)
end)
