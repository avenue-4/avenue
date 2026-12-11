-- scenarios/ui/road_menu_via_sidebar.lua: the player route (L2) for the dead-menu bug. Click the
-- sidebar's road menu, then the road button, and the network tool must be the input control.
-- The ui example of test-kernel-design.md section 4 (road_menu_via_sidebar.scn) in Lua.
-- Skipped until the button ids are known: pass them as roadmenu:<id> roadbtn:<id> (decimal or
-- 0xhex) and, when they sit under a parent window, parent:<id>.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local function id_arg(key)
  local v = argval(key)
  if not v then return nil end
  if string.sub(v, 1, 2) == "0x" then return tonumber(string.sub(v, 3), 16) end
  return tonumber(v)
end

main(function()
  case("ui.road_menu_via_sidebar", function()
    local menu, button, parent = id_arg("roadmenu"), id_arg("roadbtn"), id_arg("parent") or 0
    if not menu or not button then
      return skip("sidebar road menu/button window ids unknown (pass roadmenu: and roadbtn:)")
    end
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")

    -- GZWinClickButton <id> <parent id>: posts mouse messages 7 and 10 at the button's centre.
    must("GZWinClickButton", menu, parent)
    frames(10)
    must("GZWinClickButton", button, parent)
    frames(10)
    if sc4test then
      expect_eq(port("tool"), "cSC4ViewInputControlNetworkTool", "input control after the road button")
    end

    -- drag=true: the network tool's UI and ImplementGUIDragOperation (0x1007082ec), i.e. the
    -- cursor moves and the left button presses through GZWin commands. The command itself ends
    -- in status 2 on this path (it never sets success), so only the effect is checked.
    local before = count("Network", 30, 30, 30, 45) or 0
    call("PlaceNetwork", "Road", 30, 30, 30, 45, true)
    frames(30)
    local after = count("Network", 30, 30, 30, 45) or 0
    value("network_occupants", after - before)
    expect(after > before, "the dragged road left no network occupant")
    if sc4test then expect_eq(port("cell", 30, 40), "network", "cell 30,40") end

    must("Cancel")
    frames(5)
    if sc4test then expect_eq(port("tool"), nil, "input control after Cancel") end
    leave_city()
  end)
end)
