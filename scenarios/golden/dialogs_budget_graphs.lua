-- scenarios/golden/dialogs_budget_graphs.lua: the budget sheet, the ordinances window and one
-- history graph of London/Kensington, in the original and in the port (tools/sc4golden.py): the
-- classic UI frames, the graph drawing and the text. Each is opened the way a player does: the
-- Mayor tab, the info panel's budget button, the sheet's expand button, the ordinance income row
-- (the department window 0x0423278f, closed with Esc), then the info panel's graphs button and the
-- first graph's button. Paused. Shots:
--   dialog-budget      the expanded budget sheet
--   dialog-ordinances  the ordinances window over it
--   dialog-graphs      the expanded graph window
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

local ORDINANCES_ROW = "0xaa3ac001/0xaa3ac501"
local DEPT_WINDOW = "0x0423278f"
local GRAPHS_BUTTON = "0xe9889775/0x15200002"
local FIRST_GRAPH = "0xaa9244b6/0x00004001"

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

-- Clicks a window and parks the cursor, so no hover state or tooltip is in the picture.
local function press(target)
  local ok, why = ui_do("click:" .. target)
  if not ok then
    fail_at(2, "click " .. target .. ": " .. tostring(why))
    return false
  end
  sc4test.mouse(1000, 20)
  ui_settle(4)
  return true
end

main(function()
  case("golden.dialogs_budget_graphs", function()
    if not open_region("London") then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city("Kensington", "any")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    frames(settle)

    local ok, why = ui_route_open(UIR.MENU.budget)
    if not ok then return fail_at(1, "budget panel: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    ui_settle(4)
    if not ui_visible(UIR.BUDGET.taxes) then
      if not press(UIR.BUDGET.expand) then return end
    end
    shot("dialog-budget")

    if not press(ORDINANCES_ROW) then return end
    if not wait_until(function() return ui_visible(DEPT_WINDOW) end, 5, 30) then
      return fail_at(1, "the ordinances window did not open")
    end
    shot("dialog-ordinances")
    ui_do("key:esc")
    ui_settle(5)

    if not press(GRAPHS_BUTTON) then return end
    if not press(FIRST_GRAPH) then return end
    shot("dialog-graphs")
    leave_city()
  end)
end)
