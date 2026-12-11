-- scenarios/lua/ui_routes.lua: the clicks a player makes in a city, by window id (use("ui") first).
--
-- Every id below is a window of the game's UI resources (the .dat UI scripts, loaded the same by
-- both binaries), learned from the window tree after each click (sc4test.ui_tree, the crawler's
-- trace): the main panel 0x0987b48f holds the mode tabs, the Mayor tab shows the build bar
-- 0x69e40a1f and the info panel 0xe9889775. A build bar button opens a secondary menu
-- (cSC4View3DWin::HandleButtonActivated 0x10078afde -> InvokeSecondaryMenu 0x10078c960); its
-- buttons open the tertiary menu, a cSC4WinCatalogView whose items (roads, zones, lots, trees)
-- are drawn rows, not windows: an item is picked by its id with sc4test.click_item (the row's
-- point, crates/sc4test/src/ui.rs), and it makes the tool current.
-- Catalog item ids: networks and zones are their type numbers or network item ids, lots their
-- lot configuration IID (the same as scenarios/lua/catalog.lua), trees their flora ids.
--
-- A route is a list of click targets from the main panel down; ui_route_open clicks only the
-- steps after the deepest one already on screen (a menu button toggles its menu, so a second
-- click on an open one would close it).

UIR = {}

UIR.TAB = { god = "0x2988bc85", mayor = "0xc988bc79", mysim = "0x4988bc6a", views = "0x8988bc94" }

local MAYOR = "0xc988bc79"
local function path(...)
  local p = { MAYOR }
  local i = 1
  while arg[i] do table.insert(p, arg[i]) i = i + 1 end
  return p
end

local TRANSPORT, ZONES, UTIL, CIVIC, LAND = "0x69e40a1f/0xa994824d", "0x69e40a1f/0x0991ee13",
  "0x69e40a1f/0xe991ee2f", "0x69e40a1f/0x0991ee39", "0x69e40a1f/0x8991ee08"

-- The menus whose last click shows a catalog (or, for the tools, makes the tool current).
UIR.MENU = {
  roads = path(TRANSPORT, "0xc99237a0/0x6999bf56"),
  highways = path(TRANSPORT, "0xc99237a0/0x00000031"),
  rail = path(TRANSPORT, "0xc99237a0/0x00000029"),
  transit = path(TRANSPORT, "0xc99237a0/0x299237bf"),
  air = path(TRANSPORT, "0xc99237a0/0xe99234b3"),
  sea = path(TRANSPORT, "0xc99237a0/0xa99234a6"),
  zone_r = path(ZONES, "0x69923479/0x29920899"),
  zone_c = path(ZONES, "0x69923479/0xa998af42"),
  zone_i = path(ZONES, "0x69923479/0xc998af00"),
  power = path(UTIL, "0xe992f711/0x00000035"),
  water = path(UTIL, "0xe992f711/0x00000039"),
  garbage = path(UTIL, "0xe992f711/0x00000040"),
  police = path(CIVIC, "0x699306ed/0x00000037"),
  fire = path(CIVIC, "0x699306ed/0x00000038"),
  health = path(CIVIC, "0x699306ed/0x89dd5405"),
  education = path(CIVIC, "0x699306ed/0x00000042"),
  parks = path(CIVIC, "0x699306ed/0x00000003"),
  landmarks = path(CIVIC, "0x699306ed/0x09930709"),
  rewards = path(CIVIC, "0x699306ed/0x00000034"),
  trees = path(LAND, "0x49923239/0x4a22ea06"),
  -- Tool buttons (no catalog): the mayor brushes of DoLandscapeMenu (0x10078c690:
  -- InvokeLandscapeTool of MayorMountainHill 0xea33e2fd, MayorValleyDefault 0x0a33e37b,
  -- MayorLevelBrush 0x4a524342, the exemplar names in SimCity_1.dat) and the bulldozer.
  raise = path(LAND, "0x49923239/0xea32ddbb"),
  lower = path(LAND, "0x49923239/0x4a32ddc7"),
  level = path(LAND, "0x49923239/0xea32dde5"),
  bulldoze = { MAYOR, "0x69e40a1f/0xe999c820" },
  emergency = path("0x69e40a1f/0x6991ee42"),
  -- The info panel: the budget button (65, ShowMayorSubPanel), then the budget window
  -- 0xaa3ac000 (cSC4BudgetUIWinProc::DoWinProcMessage 0x1002e4b80).
  budget = { MAYOR, "0xe9889775/0x00000041" },
  -- The data views bar and the news ticker button of the main panel.
  views = { "0x0987b48f/0x8988bc94" },
  news = { "0x0987b48f/0x00000044" },
  mysim = { "0x0987b48f/0x4988bc6a" },
  -- The god tab's disaster button: its catalog lists the disasters (category CAT_DISASTER of
  -- cSC4View3DWin::InvokeCatalogItemCommand, an item -> InvokeDisaster 0x100783e2a).
  disasters = { "0x0987b48f/0x2988bc85", "0x0a78827a/0x69b9324a" },
}

-- Disaster catalog items: the disaster ids (instances of the exemplars 0x6534284a/0x29b6c670).
-- The meteor is an effect disaster: InvokeDisaster makes a cSC4ViewInputControlEffectDisaster
-- current, and a click on the map starts it (OnMouseUpL 0x1003bb510 -> StartDisasterEffect
-- 0x10044c356).
UIR.DISASTER = { meteor = "00000005", volcano = "00000001", ufo = "4b9547f1", robot = "0a760f65" }
-- The screen point of each disaster's catalog row (the same .dat layout in both binaries; the
-- port's catalog reports it and the golden scripts check it): meteor measured for B0379.
UIR.DISASTER_ROW = { meteor = { 125, 452 }, robot = { 125, 501 }, ufo = { 125, 305 } }
UIR.EFFECT_DISASTER_TOOL = "cSC4ViewInputControlEffectDisaster"

-- The tools (port("tool") names) each kind of route ends in.
UIR.NET_TOOL, UIR.ZONE_TOOL, UIR.LOT_TOOL = "cSC4ViewInputControlNetworkTool", "cSC4ViewInputControlZone",
  "cSC4ViewInputControlPlaceLot"
UIR.FLORA_TOOL, UIR.TERRAIN_TOOL = "cSC4ViewInputControlFlora", "cSC4ViewInputControlTerrainScrubber"

-- Networks by the robot's kind names: { menu, catalog item id }. DirtRoad has no menu item.
UIR.NET = {
  Road = { "roads", "8c329937" }, OneWayRoad = { "roads", "0be099c1" }, Avenue = { "roads", "2b730c5b" },
  Street = { "roads", "ea6e379d" }, GroundHighway = { "highways", "0be0998f" }, Highway = { "highways", "00000031" },
  Rail = { "rail", "00000029" }, Monorail = { "rail", "4be099de" }, LightRail = { "transit", "2b79e398" },
  Subway = { "transit", "299237bf" }, PowerLine = { "power", "00000032" }, Pipe = { "water", "2992f72c" },
}

-- Zones by PlaceZone type: { menu, item id } (the item id is the zone type; 0 dezones).
UIR.ZONE = {
  [0] = { "zone_r", "00000000" }, [1] = { "zone_r", "00000001" }, [2] = { "zone_r", "00000002" },
  [3] = { "zone_r", "00000003" }, [4] = { "zone_c", "00000004" }, [5] = { "zone_c", "00000005" },
  [6] = { "zone_c", "00000006" }, [7] = { "zone_i", "00000007" }, [8] = { "zone_i", "00000008" },
  [9] = { "zone_i", "00000009" }, [14] = { "garbage", "0000000e" },
}

-- The catalog menus that hold lots, in the order they are searched for a lot id not seen yet.
UIR.LOT_MENUS = { "power", "water", "garbage", "fire", "police", "health", "education", "parks", "transit",
  "rail", "landmarks", "rewards", "air", "sea" }

-- The budget window (SC4BudgetUIWinProc, ids of crates/sc4ui/src/budget_ui_win_proc.rs): the page
-- buttons 0xaa3ac500 + k of the expanded sheet 0xaa3ac001 (k 0 taxes -> DisplayTaxesWindow
-- 0x1002e6c7a, the modal 0xaa3ac002; 13 loans -> DisplayLoanWindow 0x1002e7226, the modal
-- 0x4a4c3342), the expand button 0xaa3ac50e of the small sheet.
UIR.BUDGET = {
  expand = "0xaa3ac000/0xaa3ac50e", taxes = "0xaa3ac001/0xaa3ac500", loans = "0xaa3ac001/0xaa3ac50d",
  taxes_win = "0xaa3ac002", tax_edit0 = 256, taxes_ok = "0xaa3ac002/0xaa4c353b",
  loan_win = "0x4a4c3342", loan_accept = "0x4a4c3342/0xaa4c33e6", loan_close = "0x4a4c3342/0x0a4c3354",
  loan_spinner = "0xca4c332d/0x8a4c34d4", loan_amount = "0x4a4c3342/0x0a4c3409",
  -- The expense rows 0xaa3ac505..0xaa3ac50c (pages 5..12: DoSubBudgetWindow of a department
  -- group) and the department window they open (ID_SUB_BUDGET_WINDOW 0x0423278f).
  first_dept = 5, last_dept = 12, dept_win = "0x0423278f",
}

--- True when `target` (an id or a/b ids) is a visible window.
function ui_visible(target)
  if not (sc4test and sc4test.ui_find) then return false end
  local x = sc4test.ui_find(target)
  return x ~= nil
end

local function hex(s) return tonumber(s, 16) end
UIR.hex = hex

--- The catalog rows on screen: { [item id] = { view, index, enabled, shown } }.
function ui_catalog()
  local out = {}
  local t = port("catalog") or ""
  for line in string.gfind(t, "[^\n]+") do
    local _, _, view, idx, id, e, x = string.find(line, "^(%S+) (%d+) 0x(%x+) %S+ e=(%d) (%S+)")
    if id then out[string.lower(id)] = { view = view, index = tonumber(idx), enabled = e == "1", shown = x ~= "-" } end
  end
  return out
end

--- Clicks the steps of `route` after the deepest one already visible. true, or nil, why.
function ui_route_open(route)
  local n = table.getn(route)
  local k = n
  while k >= 1 and not ui_visible(route[k]) do k = k - 1 end
  if k == 0 then return nil, "no step of the route on screen (first " .. route[1] .. ")" end
  local i = k
  while i <= n do
    if not ui_visible(route[i]) then return nil, "step " .. i .. " " .. route[i] .. " not on screen after the clicks before it" end
    local ok, d = ui_do("click:" .. route[i])
    if not ok then return nil, "click " .. route[i] .. ": " .. tostring(d) end
    frames(3)
    i = i + 1
  end
  return true
end

--- The catalog item `id` (hex string) of menu `menu` clicked the way a player does; then
--- waits for `tool` (when given) to be current. true, or nil, why.
function ui_pick(menu, id, tool)
  id = string.lower(id)
  local c = ui_catalog()[id]
  if not c then
    local ok, why = ui_route_open(UIR.MENU[menu])
    if not ok then return nil, menu .. ": " .. why end
    c = ui_catalog()[id]
    if not c then return nil, menu .. ": item 0x" .. id .. " not in the catalog the route shows" end
  end
  if not c.enabled then return nil, menu .. ": item 0x" .. id .. " is disabled" end
  if not c.shown then
    local ok, why = sc4test.scroll_item(hex(id))
    if not ok then return nil, menu .. ": scroll to 0x" .. id .. ": " .. tostring(why) end
    ui_settle(3)
  end
  local ok, why = sc4test.click_item(hex(id))
  if not ok then return nil, menu .. ": click item 0x" .. id .. ": " .. tostring(why) end
  ui_settle(5)
  if tool and not wait_until(function() return port("tool") == tool end, 5, 30) then
    return nil, menu .. ": item 0x" .. id .. " gave tool " .. tostring(port("tool")) .. ", not " .. tool
  end
  return true
end

--- A tool button route (no catalog): the clicks, then `tool` current.
function ui_tool_button(menu, tool)
  if port("tool") == tool then return true end
  local ok, why = ui_route_open(UIR.MENU[menu])
  if not ok then return nil, menu .. ": " .. why end
  if not wait_until(function() return port("tool") == tool end, 5, 30) then
    return nil, menu .. ": the button gave tool " .. tostring(port("tool")) .. ", not " .. tool
  end
  return true
end

--- The screen point of cell (x, z), when a player could point at it.
function ui_cell_point(x, z)
  local ok, sx, sy = sc4test.map_point(x, z)
  if ok then return sx, sy end
  return nil, sx
end

--- Pans the view to the middle of a box of cells (View3DWin's SetViewTarget, 0x1007078c3, what
--- the minimap click does) and zooms out until both corners are on screen. A corner under a
--- window that follows the cursor (a catalog callout, the cost tip) gets the cursor moved onto
--- it first, as a hand does before pressing. true, or nil, why.
function ui_show_cells(x1, z1, x2, z2)
  call("SetViewTarget", "cell", math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2))
  frames(2)
  local tries = 0
  while true do
    local a, why1 = ui_cell_point(x1, z1)
    local b, why2 = ui_cell_point(x2, z2)
    if a and b then return true end
    local why = (not a and why1) or why2
    if tries >= 4 then return nil, tostring(why) end
    local _, _, sx, sy = string.find(tostring(why), " at (%-?%d+),(%-?%d+) is covered")
    if sx and tries < 2 then
      sc4test.mouse(tonumber(sx), tonumber(sy))
      ui_settle(2)
    else
      call("ZoomOut")
      frames(3)
    end
    tries = tries + 1
  end
end
