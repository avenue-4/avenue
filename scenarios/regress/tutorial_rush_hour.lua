-- scenarios/regress/tutorial_rush_hour.lua: T1. Loading the Rush Hour tutorial must bring up its
-- panel: cSC4TutorialUIWinProc::Init (0x1000b6d8c) creates it from script and fills the task list.
-- The regress example of test-kernel-design.md section 4 (tutorial_rush_hour.scn) in Lua.
-- Arguments: winid:<decimal or 0xhex> overrides the panel's window id.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

-- 0x0a35f767: the child window Init looks up in the panel it creates (GetChildWindowFromID
-- 171308903, SC4TutorialUIWinProc.cpp:189 onwards), per crates/sc4scn's tutorial_rush_hour.scn on
-- kernel/main. Unverified: present only when Init got that far.
local function window_id()
  local v = argval("winid")
  if v then
    if string.sub(v, 1, 2) == "0x" then return tonumber(string.sub(v, 3), 16) end
    return tonumber(v)
  end
  return tonumber("0a35f767", 16)
end

main(function()
  case("regress.tutorial_rush_hour", function()
    if not open_region("Timbuktu") then return end
    -- LaunchCity matches the city's own name (GetCityName), which the save holds as
    -- "Rush Hour Tutorial" (Regions/Timbuktu/City - Rush Hour Tutorial.sc4).
    if not enter_city("Rush Hour Tutorial", "any") then return end
    value("app_state", app_state())
    local id = window_id()
    -- GZWinIsWindowPresent <id> <parent id> (cGZWinCommandSystemSupport::GetWindow: recursive
    -- from the main window; 0 = no parent): status 0 when found.
    local found = wait_until(function() return call("GZWinIsWindowPresent", id, 0) == 0 end, 60, 600)
    expect(found, "tutorial panel window " .. tostring(id) .. " absent after 600 frames")
    if sc4test then port("dump", SC4L.result_path .. ".dump") end
    leave_city()
  end)
end)
