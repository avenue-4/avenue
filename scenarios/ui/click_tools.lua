-- scenarios/ui/click_tools.lua: the left click of two view tools, as a player makes it (B0378,
-- B0376). In Kensington, paused: the Mayor bulldozer (build bar 0xe999c820) clicked on a cell
-- with a building, and the trees catalog's Maple (0x16600000) clicked on an empty cell. Values:
-- the buildings on the bulldozed cell and the flora on the planted cell, before and after; with
-- SC4TEST_GPU=1 the shots shot-bulldoze_hover/after and shot-tree_hover/after show the view.
-- B0378's root cause was visual only (the building left the occupant manager but its model
-- stayed in the renderer): compare the two bulldoze shots.
--
-- Why: the owner's play (2026-11-18) saw the bulldozer highlight a building red but never
-- demolish it, and the tree tool plant nothing; the hover (OnMouseMove) works in both. In the
-- original the click demolishes (cSC4ViewInputControlDemolish::OnMouseDownL/OnMouseUpL) and
-- plants (cSC4ViewInputControlFlora::OnMouseDownL 0x1003b6f7c).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("ui_routes")

-- `shot`: a name for the screen (sc4test.shot; the 3D view only with SC4TEST_GPU=1) with the
-- cursor resting on the cell, and again 30 frames after the click.
local function click_cell(x, z, shot)
  local ok, why = ui_show_cells(x, z, x, z)
  if not ok then return nil, "cell off screen: " .. tostring(why) end
  local sx, sy = ui_cell_point(x, z)
  sc4test.mouse(sx, sy)
  ui_settle(3)
  if shot then port("shot", shot .. "_hover") frames(2) end
  ok, why = sc4test.map_click(x, z, "left")
  if not ok then return nil, "map_click: " .. tostring(why) end
  ui_settle(10)
  if shot then frames(30) port("shot", shot .. "_after") frames(2) end
  return true
end

-- The first cell (scanning from the view's centre outwards along x) that holds `kind` (or,
-- with `empty`, holds nothing of the kinds given).
local function find_cell(pred)
  local w, h = city_size()
  local cx, cz = math.floor(w / 2), math.floor(h / 2)
  local r = 0
  while r < 40 do
    local dz = -r
    while dz <= r do
      local dx = -r
      while dx <= r do
        local x, z = cx + dx, cz + dz
        if x >= 0 and z >= 0 and x < w and z < h and pred(x, z) then return x, z end
        dx = dx + 1
      end
      dz = dz + 1
    end
    r = r + 1
  end
  return nil
end

main(function()
  case("ui.click_tools", function()
    if not port_has("click_item") then return skip("no sc4test UI entries") end
    if not ui_base("city:London/Kensington") then return end
    local bx, bz = find_cell(function(x, z) return (count("Building", x, z, x, z) or 0) > 0 end)
    if not expect(bx ~= nil, "no building cell near the centre") then return end
    value("bulldoze.cell", bx .. "," .. bz)
    value("bulldoze.before", count("Building", bx, bz, bx, bz) or 0)
    local ok, why = ui_tool_button("bulldoze", "cSC4ViewInputControlDemolish")
    value("bulldoze.tool", ok and "ok" or tostring(why))
    if ok then
      -- The building must leave the picture too, not only the occupant manager.
      ok, why = click_cell(bx, bz, "bulldoze")
      value("bulldoze.click", ok and "ok" or tostring(why))
    end
    local after = count("Building", bx, bz, bx, bz) or 0
    value("bulldoze.after", after)
    expect(after == 0, "the bulldozer click left the building on " .. bx .. "," .. bz)
    ui_do("key:esc")
    frames(5)

    local tx, tz = find_cell(function(x, z)
      return (count({ "Building", "Network", "Flora", "Prop" }, x, z, x, z) or 0) == 0
    end)
    if not expect(tx ~= nil, "no empty cell near the centre") then return end
    value("tree.cell", tx .. "," .. tz)
    value("tree.before", count("Flora", tx, tz, tx, tz) or 0)
    ok, why = ui_pick("trees", "16600000", "cSC4ViewInputControlFlora")
    value("tree.tool", ok and "ok" or tostring(why))
    if ok then
      ok, why = click_cell(tx, tz, "tree")
      value("tree.click", ok and "ok" or tostring(why))
    end
    local trees = count("Flora", tx, tz, tx, tz) or 0
    value("tree.after", trees)
    expect(trees > 0, "the tree tool click planted nothing on " .. tx .. "," .. tz)
    ui_do("key:esc")
    frames(5)
    leave_city()
  end)
end)
