-- scenarios/golden/mods_screen.lua: the Mods screen, PORT-ONLY (the original has no mods): blessed
-- against the port, so run it as `tools/sc4golden.py run --port-only --golden DIR [--bless]
-- scenarios/golden/mods_screen.lua`, never against the original. The Mods button is the port's
-- addition to the Play Options dialog (crates/sc4ui/src/game_preferences.rs, id::MODS 0x6d6fffd0, on
-- Credits' row); it shows only when a mod is discovered. Run with the demo mods: SC4_MODS and
-- SC4_MODS_SETTINGS (crates/sc4mods/src/names.rs) pointing to a folder with the demo .citymod
-- packages and an empty settings folder; the compiled-in code mods are listed even with none.
-- Opened the way a player does (options strip, gear button, Mods), closed with the screen's Cancel
-- (layout::CANCEL 0x6d6f4003). Paused. Shots:
--   mods_play     Play Options with the Mods button
--   mods_screen   the Mods screen open
--   mods_closed   after Cancel, back in Play Options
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

local OPTIONS_STRIP = "0x8988bc94"   -- the main panel's "..." button
local STRIP_PLAY = "0xca58ebb7"      -- the strip's gear button (Play Options)
local MODS = "0x6d6fffd0"            -- the port's Mods button
local MODS_CANCEL = "0x6a57da48"     -- the Mods screen's retail frame Cancel (Graphic Options ID_CANCEL)
local PLAY_CANCEL = "0x6a57da48"     -- Play Options' Cancel

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

main(function()
  case("golden.mods_screen", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    frames(30)
    local ok, why = ui_do("click:" .. OPTIONS_STRIP)
    if not ok then return fail_at(1, "options strip: " .. tostring(why)) end
    sc4test.mouse(0, 0)
    ui_settle(4)
    ok, why = ui_do("click:" .. STRIP_PLAY)
    if not ok then return fail_at(1, "play options: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    shot("mods_play")
    ok, why = ui_do("click:" .. MODS)
    if not ok then return fail_at(1, "mods button: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    shot("mods_screen")
    ok, why = ui_do("click:" .. MODS_CANCEL)
    if not ok then return fail_at(1, "mods cancel: " .. tostring(why)) end
    sc4test.mouse(1000, 20)
    ui_settle(10)
    shot("mods_closed")
    ok, why = ui_do("click:" .. PLAY_CANCEL)
    if not ok then return fail_at(1, "play cancel: " .. tostring(why)) end
    ui_settle(10)
    if ui_modal_nest() ~= 0 then
      return fail_at(1, "a modal dialog is still open after both Cancels")
    end
    frames(2)
    leave_city()
  end)
end)
