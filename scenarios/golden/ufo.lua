-- scenarios/golden/ufo.lua: the UFOs disaster over London/Kensington, in the original and in
-- the port (tools/sc4golden.py), as meteor.lua (B0393: the owner never saw it in the port). The god
-- tab's disaster menu, its UFOs row (InvokeDisaster 0x100783e2a makes a
-- cSC4ViewInputControlEffectDisaster current), then a left click on the cell under the view's
-- centre (OnMouseUpL 0x1003bb510 -> StartDisasterEffect 0x10044c356). The body is
-- the effect "ufo_control" -> "ufo": the particle ufo_body_base whose slave effect carries the model-based ufo_singlemesh (model 0x11730000).
-- Shots: t1..t8 every 30 frames from the click's delivery, judged by eye.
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
  case("golden.ufo", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    local ok, why = ui_route_open(UIR.MENU.disasters)
    if not ok then return fail_at(1, "disaster menu: " .. tostring(why)) end
    ui_settle(15)
    -- The catalog rows are drawn, not windows, and the original's e2e dylib has no catalog
    -- entry: the disaster's row is pressed at its screen point (the same .dat layout in both; the
    -- port's catalog reports the point, checked here) with a drag that starts and ends on it.
    local mx, my = UIR.DISASTER_ROW.ufo[1], UIR.DISASTER_ROW.ufo[2]
    if port_has("catalog") then
      local _, _, cx, cy = string.find(port("catalog") or "", "0x" .. UIR.DISASTER.ufo .. " %S+ e=%d (%d+) (%d+)")
      if tonumber(cx) ~= mx or tonumber(cy) ~= my then
        return fail_at(1, "UFOs row at " .. tostring(cx) .. "," .. tostring(cy) .. ", not " .. mx .. "," .. my)
      end
    end
    sc4test.drag(mx, my, mx, my, "left", 1)
    ui_settle(5)
    if not wait_until(function() return port("tool") == UIR.EFFECT_DISASTER_TOOL end, 5, 30) then
      return fail_at(1, "ufo tool: got " .. tostring(port("tool")))
    end
    -- The click on the cell under the view's centre, without the settle of ui_do, so
    -- the shots start as soon as the input is delivered.
    local w, h = city_size()
    local cx, cz = port("map_center", w, h)
    if type(cx) ~= "number" then cx, cz = math.floor(w / 2), math.floor(h / 2) end
    ok, why = sc4test.map_click(cx, cz, "left")
    if not ok then return fail_at(1, "ufo click: " .. tostring(why)) end
    wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
    for k = 1, 8 do
      frames(30)
      sc4test.shot("t" .. k)
    end
    frames(2)
    call("Cancel")
    ui_settle(5)
    leave_city()
  end)
end)
