-- scenarios/golden/city_minimap.lua: the in-city minimap of London/Kensington in the original and
-- in the port (tools/sc4golden.py), for B0025 (no view outline, a click does not move the camera)
-- and the cSC4WinMiniMap census bugs (B0205..B0249: the port listed no minimap subscriptions at the
-- city census point). Paused, so nothing moves between the two runs.
--
--   minimap         the city as saved: cSC4WinMiniMap::GZPaint (0x1005c6a38) draws the camera's
--                   view as a white outline when flag +0x160 & 4 (the ctor's 7) is set
--   minimap_click   after a left click on the minimap: GZOnMouseDownL (0x1005c5048) ->
--                   CenterOnMapPoint (0x1005c506e) recentres the camera on that map point
--
-- Values: `tree` (the UI tree, to find which window is the minimap and its screen rectangle),
-- `centre0` / `centre1` (sc4test.map_center before and after the click, the cell under the view's
-- centre). The click point: arguments mx:<x> my:<y>, or mm:<window id path> (the centre of that
-- window, from ui_find). Without either, the case only records the tree and the first shot.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")

local SETTLE = 30

local function shot(name)
  frames(SETTLE)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function centre()
  local w, h = city_size()
  if not w then return "-" end
  local x, z = port("map_center", w, h)
  return tostring(x) .. "," .. tostring(z)
end

main(function()
  case("golden.city_minimap", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)
    value("tree", port("ui_tree"))
    shot("minimap")

    local mx, my = argnum("mx", nil), argnum("my", nil)
    local mm = argval("mm")
    if not mx and mm then
      local x, y, w, h = port("ui_find", mm)
      if x then mx, my = x + math.floor(w / 2), y + math.floor(h / 2) end
    end
    if not (mx and my) then
      note("no minimap point (mx/my or mm): only the tree and the first shot")
      return
    end
    local c0 = centre()
    value("centre0", c0)
    sc4test.mouse(mx, my)
    ui_settle(4)
    port("drag", mx, my, mx, my, "left", 1)
    ui_settle(10)
    local c1 = centre()
    value("centre1", c1)
    shot("minimap_click")
    expect(c1 ~= c0, "a left click on the minimap moves the camera (CenterOnMapPoint 0x1005c506e)")
  end)
end)
