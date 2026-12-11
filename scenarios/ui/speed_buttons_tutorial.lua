-- scenarios/ui/speed_buttons_tutorial.lua: the main panel's speed buttons in a tutorial city
-- (B0282). The bug was seen in the region's 10th city, which in Timbuktu is a tutorial: the
-- tutorial's current task disables every button whose id is not in its button list
-- (cSC4TutorialUIWinProc::ShowUIHintsForUsers 0x1000bb28e -> sEnumFuncDisableButtons
-- 0x1000bb601: SetFlag(2, task->HasButtonGUID(id)) on each cIGZWinBtn). Both binaries load the
-- same tutorial city and click the fast speed button 0x8998bbdf through GZWinClickButton (mouse
-- messages at the button's centre, so a disabled button ignores them, as a player's click);
-- values: whether the date moves before and after the click.
-- Arguments: city:<name> (default "Getting Started Tutorial").
-- Checked: a disabled button ignores a click and an enabled one works, so after the click on the fast speed button the
-- date runs exactly when the simulation already ran or the button is enabled (read with sc4test.ui_find, where it
-- exists); the click is a command that answers 0.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local FAST, SLOW, MEDIUM, PAUSE = "0x8998bbdf", "0x6a4fbb31", "0x4a4fbb60", "0xc998bb81"

local function moved(n)
  local d0 = sim_day()
  frames(n)
  return sim_day() ~= d0
end

main(function()
  case("ui.speed_buttons_tutorial", function()
    if not open_region("Timbuktu") then return end
    if not enter_city(argval("city", "Getting Started Tutorial"), "any") then return end
    frames(60)
    local runs = moved(120)
    value("date_runs", tostring(runs))
    local fast_found, fast_enabled = false, false
    if sc4test and sc4test.ui_find then
      for _, b in ipairs({ PAUSE, SLOW, MEDIUM, FAST }) do
        local x, _, _, _, vis, en = sc4test.ui_find(b)
        note("button " .. b .. " visible " .. tostring(vis) .. " enabled " .. tostring(en) .. " at " .. tostring(x))
        if b == FAST then
          fast_found = x ~= nil
          fast_enabled = en == true or en == 1 or en == "1" or en == "true"
        end
      end
    end
    local st = call("GZWinClickButton", tonumber(string.sub(FAST, 3), 16), 0)
    value("click_fast", st)
    frames(10)
    local runs_after = moved(120)
    value("date_runs_after_fast", tostring(runs_after))
    expect_eq(st, 0, "GZWinClickButton on the fast speed button")
    if fast_found then
      expect_eq(runs_after, runs or fast_enabled, "the date after a click on the fast button (it was " .. (runs and "running" or "paused") .. ", button enabled " .. tostring(fast_enabled) .. ")")
    end
    leave_city()
  end)
end)
