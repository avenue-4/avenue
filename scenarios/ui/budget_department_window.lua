-- scenarios/ui/budget_department_window.lua: a player opens a department's budget window.
-- Mayor tab (0xc988bc79), the info panel's budget button (65), the expand button of the small
-- sheet (0xaa3ac50e), then the expense rows 0xaa3ac505..0xaa3ac50c of the sheet 0xaa3ac001:
-- each is a page of cSC4BudgetUIWinProc::DoWinProcMessage (0x1002e4b80) that calls
-- DoSubBudgetWindow (0x1002e700a), which shows the modal department window 0x0423278f
-- (cSC4SubBudgetWindow, the funding sliders). In the port no window comes up.
-- The ids are the game's UI resources (the same in both binaries); window ids, never pixels.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("ui")

local function visible(t) return sc4test.ui_find(t) ~= nil end

main(function()
  case("ui.budget_department_window", function()
    if not (sc4test and sc4test.click) then return skip("needs the sc4test UI entries") end
    if not play_open_city("Berlin", "Tegel") then return end
    frames(30)
    ui_do("click:0xc988bc79")
    expect(ui_do("click:0xe9889775/0x00000041"), "budget button")
    if not visible("0xaa3ac001/0xaa3ac500") then expect(ui_do("click:0xaa3ac000/0xaa3ac50e"), "expand the sheet") end
    if not expect(visible("0xaa3ac001/0xaa3ac505"), "expense row 0xaa3ac505 on screen") then return end
    -- Fire (page 5..12 are the department groups; any of them must open the window).
    local opened = 0
    local k = 5
    while k <= 12 do
      local row = string.format("0xaa3ac001/0x%08x", tonumber("aa3ac500", 16) + k)
      if visible(row) then
        ui_do("click:" .. row)
        local got = wait_until(function() return visible("0x0423278f") end, 5, 30)
        value("page" .. k, got and "window" or "nothing")
        if got then
          opened = opened + 1
          ui_do("key:esc")
          frames(5)
        end
      end
      k = k + 1
    end
    expect(opened > 0, "no expense row of the budget opened a department window 0x0423278f")
  end)
end)
