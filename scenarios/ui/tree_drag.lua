-- scenarios/ui/tree_drag.lua: the Mayor tree tool dragged over an empty block, as a player
-- plants trees (B0376). In Timbuktu's new small tile, paused, the trees catalog's Maple
-- (0x16600000) dragged over cells 22..25 x 22..25 (terrain only). Values: the flora occupants
-- of the block before and after; with SC4TEST_GPU=1 the shots shot-trees_before/after (two
-- frames apart, the same light) show whether the trees appear.
--
-- Why: the owner's play (2026-11-18) saw the tree tool place no tree. In the original a drag
-- with the button down plants along the path (cSC4ViewInputControlFlora::OnMouseDownL
-- 0x1003b6f7c sets the drag flag +0x49, OnMouseMove 0x1003b71e8 plants while it is set).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")
use("play")

main(function()
  case("ui.tree_drag", function()
    if not port_has("click_item") then return skip("no sc4test UI entries") end
    if not play_new_city("Timbuktu", "small") then return end
    local x1, z1, x2, z2 = 22, 22, 25, 25
    local n0 = count("Flora", x1, z1, x2, z2) or 0
    value("trees.before", n0)
    local ok, why = ui_pick("trees", "16600000", "cSC4ViewInputControlFlora")
    value("trees.tool", ok and "ok" or tostring(why))
    if not ok then return end
    ok, why = ui_show_cells(x1, z1, x2, z2)
    if not ok then value("trees.view", tostring(why)) return end
    -- Closer, so a tree is a few dozen pixels in the shots.
    call("ZoomIn")
    call("ZoomIn")
    frames(5)
    local sx, sy = ui_cell_point(x1, z1)
    sc4test.mouse(sx, sy)
    ui_settle(2)
    port("shot", "trees_before")
    frames(1)
    ok, why = sc4test.map_drag(x1, z1, x2, z2, "left", 16)
    value("trees.drag", ok and "ok" or tostring(why))
    ui_settle(2)
    port("shot", "trees_after")
    frames(2)
    local n1 = count("Flora", x1, z1, x2, z2) or 0
    value("trees.after", n1)
    expect(n1 > n0, "the dragged tree tool planted nothing (" .. n0 .. " -> " .. n1 .. ")")
    ui_do("key:esc")
    frames(5)
    leave_city()
  end)
end)
