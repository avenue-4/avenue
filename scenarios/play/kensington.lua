-- scenarios/play/kensington.lua: the shipped founded city London/Kensington, one check per case,
-- each from a fresh load of the city (the family driver leaves and re-enters it between cases).
-- These are the kernel's first .scn scenarios (kensington_*.scn, get_simulation_date.scn,
-- load_city_command.scn on kernel/main) in Lua. Arguments: those of lua/family.lua; the base is
-- base:London/Kensington unless given.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")

local cases = {}
local function add(name, run)
  table.insert(cases, { name = name, run = run })
end

-- LoadCity "Kensington" any (cSC4WinRegionScreen::ProcessCommand 0x10023a1fc -> LaunchCity
-- 0x10023b366) is how base_city entered; the date is readable and the funds positive.
add("load", function()
  value("app_state", app_state())
  local y, m, d = sim_date()
  value("date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  if sc4test then
    expect(y ~= nil, "GetSimulationDate gave no year")
    local f = port("funds")
    value("funds", f)
    expect((f or 0) > 0, "funds not positive")
  end
end)

-- Paused: a bulldoze empties its cells and the date does not move; QuitCity and a second
-- LoadCity give the same date back.
add("quit_reload", function()
  local d0 = sim_day()
  frames(60)
  must("Demolish", 30, 30, 33, 33)
  frames(10)
  if sc4test then expect_eq(port("cell", 31, 31), "empty", "cell 31,31 after Demolish") end
  expect_eq(sim_day(), d0, "date while paused")
  if not leave_city() then return end
  if not enter_city("Kensington", "any") then return end
  call("SimSpeedPause")
  -- The reload starts again from the city file's date and runs some frames before the pause, so
  -- it does not give d0 back: the original's own run (2026-11-18, scenarios/evidence/original-stage1/
  -- kensington.quit_reload/steps.txt; B0277) loads at day 2453826 both times and pauses at
  -- 2453833 the first time, 2453836 after the reload (29 frames each). What holds in the
  -- original is the paused date after the reload.
  local d1 = sim_day()
  expect(d1 ~= nil, "no date after the reload")
  if d1 and d0 then value("reload_day_delta", d1 - d0) end
  frames(30)
  expect_eq(sim_day(), d1, "date while paused after the reload")
end)

-- Unpaused, the date moves (invariant 4).
add("days", function()
  if sim_day() == nil then return skip("GetSimulationDate gave no day number") end
  must("SimSpeedFast")
  local moved = days(3)
  must("SimSpeedPause")
  expect(moved, "the date did not move 3 days")
end)

-- PlaceNetwork <type> x1 z1 x2 z2 false (0x100707c7c): the network tool directly. Paused, the
-- original charges nothing until the game runs again (kernel/K10), so the result is recorded and the
-- funds delta is not checked.
add("road_cost", function()
  value("result", must("PlaceNetwork", "Road", 30, 30, 30, 45, false))
  frames(2)
  if sc4test then
    local kind, detail = port("cell", 30, 40)
    expect_eq(kind, "network", "cell 30,40")
    expect_eq(detail, "Road", "network type at 30,40")
  end
end)

add("powerline", function()
  value("result", must("PlaceNetwork", "PowerLine", 30, 30, 30, 45, false))
  frames(2)
  -- The probe reads the line's cell as one occupant without network bits, in the original too
  -- (B0295): .tasks/diff/play_kensington/original/kensington.powerline/steps.txt step 7
  -- `sc4test.cell 30 40 -> "building" 1`.
  if sc4test then
    local kind, detail = port("cell", 30, 40)
    expect_eq(kind, "building", "cell 30,40")
    expect_eq(detail, 1, "occupants at 30,40")
  end
end)

-- PlaceZone <zone> x1 z1 x2 z2 (0x10070711d): result 0 is the cost.
add("zone", function()
  costed("PlaceZone", 1, 30, 30, 33, 33)
  frames(2)
  if sc4test then
    local kind, detail = port("cell", 31, 31)
    expect_eq(kind, "zone", "cell 31,31")
    expect_eq(detail, 1, "zone id at 31,31")
  end
end)

-- Invariant (6): save -> reload -> same dump (port only).
add("save_reload", function()
  frames(10)
  if not port_has("save_reload_same") then return skip("no sc4test") end
  expect_save_reload_same()
end)

main(function()
  run_family("kensington", cases, { base = "London/Kensington", compare_original = true })
end)
