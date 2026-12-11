-- scenarios/lua/terrain.lua: the God mode terrain tools and the mayor's landscape tools as a player uses
-- them (use("terrain") after use("ui") and use("ui_routes")). Every step is player input by window id, so it
-- means the same on both binaries; its effect is read from the dump (`grid terrain_altitude`, compared by
-- hash; run with SC4E2E_GRIDRAW=terrain_altitude for the raw rows when a hash differs), the flora count and
-- the funds. God tab terraform button 0x49e95d2b -> secondary menu 0x49923239 (InvokeSecondaryMenu,
-- DoLandscapeMenu 0x10078c690); its catalog buttons: mountains 0xc99231da, valleys 0x152231f3,
-- level/smooth 0x29923215, animals 0x6a3d638c; the forest brush 0x899231e6 is a tool button.

TERR = {}

local GOD = "0x49e95d2b"
UIR.MENU.god_mountains = { GOD, "0xc99231da" }
UIR.MENU.god_valleys = { GOD, "0x152231f3" }
UIR.MENU.god_level = { GOD, "0x29923215" }
UIR.MENU.god_animals = { GOD, "0x6a3d638c" }
UIR.MENU.god_forest = { GOD, "0x899231e6" }

-- Catalog items (SimCity_1.dat brush exemplars): { menu route, item id, the row's y in the original's layout }.
TERR.ITEM = {
  mountain = { "god_mountains", "6a33e1ba", 57 }, hill = { "god_mountains", "aa33e18f", 106 },
  mesa = { "god_mountains", "ea312ef9", 155 }, cliffs = { "god_mountains", "ea33e145", 204 },
  valley = { "god_valleys", "2a33e1a3", 62 }, canyon = { "god_valleys", "ea312f77", 160 },
  crater = { "god_valleys", "8a33e17a", 258 },
  erosion = { "god_level", "6a4baafa", 146 }, plains = { "god_level", "ea393c05", 195 },
  quick_level = { "god_level", "ca835e0e", 244 }, soften = { "god_level", "ea313bb9", 293 },
  plateau = { "god_level", "2a312f97", 342 },
  horses = { "god_animals", "0a6f81d8", 315 }, woodland = { "god_animals", "8a6f2e83", 364 },
  maple = { "trees", "16600000", 57 },
  wild = { "god_animals", "ea353064", 413 },
}

--- Records one dump of the city (the comparison reads its grids, occupants and funds).
function TERR.snap(label)
  port("dump")
  note("snap " .. label)
end

--- Picks a catalog brush by name: the menu button by id, then a click on the brush's row where the catalog view
--- draws it (sc4test.click_item, an entry both binaries register; a fixed pixel point broke when the view moved).
--- true when the pick gave a tool (the tool is also recorded as a value).
function TERR.pick(name)
  local it = TERR.ITEM[name]
  local ok, why = ui_pick(it[1], it[2])
  value("tool." .. name, tostring(port("tool")))
  if not ok then value("pick." .. name, tostring(why)) return nil end
  return true
end

--- Drags the current brush over a box of cells, then lets it settle.
function TERR.drag(x1, z1, x2, z2, steps)
  call("SetViewTarget", "cell", math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2))
  frames(3)
  local ok, why
  -- No pre-move through map_point: the original has no such entry, and both sides must make the same calls.
  ok, why = sc4test.map_drag(x1, z1, x2, z2, "left", steps or 24)
  value("drag", ok and "ok" or tostring(why))
  ui_settle(6)
  return ok
end

--- Esc: the player drops the tool.
function TERR.drop()
  ui_do("key:esc")
  sc4test.mouse(4, 4)
  frames(12)
end

--- Pick + drag + drop + one dump, with the flora count of the box before and after.
function TERR.brush(name, x1, z1, x2, z2, steps)
  local n0 = count("Flora", x1, z1, x2, z2)
  if TERR.pick(name) then TERR.drag(x1, z1, x2, z2, steps) end
  TERR.drop()
  value("flora." .. name, tostring(n0) .. " -> " .. tostring(count("Flora", x1, z1, x2, z2)))
  TERR.snap(name)
end

--- Opens a fresh unfounded tile of the region in the God tab, paused. true on success.
function TERR.new_tile(region, size)
  if not open_region(region) then return false end
  if not new_city(size or "small") then return false end
  call("SimSpeedPause")
  frames(30)
  ui_do("click:" .. GOD)
  frames(5)
  return true
end

--- A mayor-mode landscape brush (UIR.MENU raise / lower / level: tool buttons of the landscape menu 0x49923239 of
--- a founded city) dragged over a box, with the funds before and after (the cost the brush charges) and one dump.
function TERR.mayor_brush(menu, x1, z1, x2, z2, steps)
  local f0 = port("funds")
  local ok, why = ui_tool_button(menu, UIR.TERRAIN_TOOL)
  value("mayor." .. menu .. ".pick", ok and "ok" or tostring(why))
  if ok then TERR.drag(x1, z1, x2, z2, steps) end
  TERR.drop()
  local f1 = port("funds")
  if f0 ~= nil and f1 ~= nil then value("mayor." .. menu .. ".cost", f0 - f1) end
  TERR.snap("mayor_" .. menu)
end

--- Names and founds the open tile with the popups on for the frames after, as a player's game (the edge
--- reconciliation 0x10073f916 sends the edges message the power simulator waits for only with popups on); the
--- mismatch dialog is answered "no". Paused at the end.
function TERR.found(name)
  call("SimSpeedPause")
  call("SetCityName", name)
  call("SetPopupModalDialogsEnabled", true)
  must("SetCityEstablished", true)
  frames(SC4L.settle_frames)
  local n = 0
  while n < 4 and sc4test.ui_find("0x6a4d0a59") do
    if not sc4test.click("0x6a4d0a71") then sc4test.click("0x6a4d0a6b") end
    frames(10)
    n = n + 1
  end
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  frames(5)
end
