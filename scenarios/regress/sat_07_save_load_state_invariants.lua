-- scenarios/regress/sat_07_save_load_state_invariants.lua: the state of a living town across save, exit and load.
--   reload_keeps_every_setting: a town grown three months with its taxes, ordinances and a bond set by hand; saved,
--     left and opened again: the treasury, the date, the population, the lots, the network cells, the twelve tax
--     rates and every ordinance flag are exactly what they were; a month later the date has moved by exactly one
--     month and the settings are still there;
--   second_session_survives_two_reloads: a road laid in the reloaded town is in the second save, and the second reload
--     gives the same state again;
--   port_save_reload_and_records: the test kernel's own save -> reload -> same-dump check of the grown town, with the
--     tax rates, ordinance flags and the city's invariants the same on both sides of it.
-- Behaviour: a saved city keeps its funds, date, population, lot and network counts, tax rates and ordinance flags
--   bit for bit, and what the player does in the loaded city goes into the next save.
-- Why: the save/exit/open flow is that of diff/adv_save_reload_stress.lua (the original game keeps funds, population,
--   lots, pipes and the date exactly over it); the rates, flags and network counts are the other saved state a player
--   would notice if it changed. Not compared: the power and water counts and the occupant total, which a load
--   rebuilds on its first simulation step.
-- Port only (the funds, the rates, the ordinance flags, the dump and the kernel's save check are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_07
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("invariants")

local NAMES = { "Ordinance - Smoke Detectors", "Ordinance - Neighborhood Watch", "Ordinance - Free Clinics",
  "Ordinance - Youth Curfew", "Ordinance - Shuttle Service" }

-- The id of an ordinance by its catalog name (nil when the catalog lacks it).
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- A snapshot with the date, the whole-city network count and the state a save must keep.
local function look(tag)
  local s = snapshot(tag)
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  return s, y, m, d
end

local function run_months(first, last, prefix)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look(prefix .. k)
    k = k + 1
  end
  return true
end

-- SimSpeedPause is a toggle, so a second call would resume the city. A speed command always resumes,
-- which makes the pair end paused whatever the state was.
local function pause()
  call("SimSpeedSlow")
  call("SimSpeedPause")
end

-- SaveCity, QuitCity, load of the same city with popups on for the settle frames (as diff/reload_parity.lua).
local function reenter(name)
  pause()
  frames(2)
  expect_eq(call("SaveCity"), 0, "SaveCity")
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  pause()
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  pause()
  frames(5)
  return true
end

-- The twelve rates and the five ordinance flags, as one comparable string each.
local function settings()
  local r, i = {}, 0
  while i <= 11 do
    table.insert(r, tostring(port("tax", i)))
    i = i + 1
  end
  local o = {}
  i = 1
  while NAMES[i] do
    local av, on = port("ordinance", oid(NAMES[i]))
    table.insert(o, tostring(av) .. ":" .. tostring(on))
    i = i + 1
  end
  return table.concat(r, ","), table.concat(o, ",")
end

-- Everything a save must keep, compared field by field with what it was before the save.
local function same_state(a, b, tag)
  if not a or not b then
    fail_at(1, tag .. ": a snapshot is missing")
    return
  end
  local keep = { "pop", "funds", "lots", "pipes", "net0", "net3", "net4" }
  local i = 1
  while keep[i] do
    expect_eq(snapnum(b, keep[i]), snapnum(a, keep[i]), tag .. ": " .. keep[i] .. " changed over the reload")
    i = i + 1
  end
  expect_eq(b.date, a.date, tag .. ": the date changed over the reload")
end

-- Coal plant, road x = 11, residential x 12..15, light industry x 7..10, commerce, pipe and tower; the city has the
-- unique `name` (LoadCity picks a city by name, and the cases share one user directory).
local function town(name)
  if not play_new_city("Timbuktu", "small") then return false end
  expect_eq(call("SetCityName", name), 0, "SetCityName")
  PLAY.speed = argval("speed", "fast")
  pause()
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_zone(4, 12, 45, 15, 50, "zone.C")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("regress.sat_07_save_load_state_invariants.reload_keeps_every_setting", function()
    if not port_has("ordinance") then return skip("port only: the rates and flags are the test kernel's") end
    local name = "SatSaveSettings"
    if not town(name) then return end
    -- The hand-set state: distinct rates, three ordinances, a bond.
    local i = 0
    while i <= 11 do
      port("set_tax", i, i + 4)
      i = i + 1
    end
    expect_eq(port("tax", 11), 15, "the last rate before the save")
    if not run_months(1, 1, "g") then return end
    i = 1
    while i <= 3 do
      expect_eq(port("set_ordinance", oid(NAMES[i]), true), true, "SetOrdinanceOn " .. NAMES[i])
      i = i + 1
    end
    local ok, borrowed = port("bond", 10000)
    expect_eq(ok, true, "the bond was granted")
    expect_eq(borrowed, 10000, "borrowed so far")
    if not run_months(2, 3, "g") then return end
    local pre, y0, m0 = look("pre")
    local rates0, flags0 = settings()
    local b0 = count("Building", 0, 0, 63, 63)
    local n0 = count("Network", 0, 0, 63, 63)
    expect(b0 > 2, "nothing grew before the save: the reload would prove nothing")
    expect(snapnum(pre, "net0") > 0, "no road cell in the snapshot")
    expect_eq(rates0, "4,5,6,7,8,9,10,11,12,13,14,15", "the rates before the save")

    if not expect(reenter(name), "the city did not reload") then return end
    local post, y1, m1 = look("post")
    same_state(pre, post, "reload")
    local rates1, flags1 = settings()
    expect_eq(rates1, rates0, "the tax rates changed over the reload")
    expect_eq(flags1, flags0, "the ordinance flags changed over the reload")
    expect_eq(count("Building", 0, 0, 63, 63), b0, "the building count changed over the reload")
    expect_eq(count("Network", 0, 0, 63, 63), n0, "the network count changed over the reload")
    expect_eq(y1 * 12 + m1, y0 * 12 + m0, "the calendar month changed over the reload")

    -- The loaded city goes on: one month later, one month on the calendar and the same settings.
    if not run_months(4, 4, "after") then return end
    local later, y2, m2 = look("later")
    expect_eq(y2 * 12 + m2, y1 * 12 + m1 + 1, "the date moved by one month after the reload")
    local rates2, flags2 = settings()
    expect_eq(rates2, rates0, "the tax rates changed in the month after the reload")
    expect_eq(flags2, flags0, "the ordinance flags changed in the month after the reload")
    expect(snapnum(later, "funds") ~= snapnum(post, "funds"), "the treasury did not move in the month after the reload")
    leave_city()
  end)

  case("regress.sat_07_save_load_state_invariants.second_session_survives_two_reloads", function()
    if not port_has("dump") then return skip("port only: the counts are read from the state dump") end
    local name = "SatSaveTwice"
    if not town(name) then return end
    if not run_months(1, 1, "g") then return end
    local pre1 = look("pre1")
    if not expect(reenter(name), "the first reload failed") then return end
    local post1 = look("post1")
    same_state(pre1, post1, "first reload")

    -- A second session: a road of five cells in the empty ground east of the town.
    local roads = snapnum(post1, "net0")
    local whole = count("Network", 0, 0, 63, 63)
    expect_eq(call("PlaceNetwork", "Road", 20, 6, 20, 10, false), 0, "PlaceNetwork in the second session")
    frames(5)
    expect_eq(count("Network", 20, 6, 20, 10), 5, "network cells of the new road")
    expect_eq(count("Network", 0, 0, 63, 63), whole + 5, "network cells of the city with the new road")
    local pre2 = look("pre2")
    expect_eq(snapnum(pre2, "net0"), roads + 5, "road cells in the snapshot with the new road")
    if not expect(reenter(name), "the second reload failed") then return end
    local post2 = look("post2")
    same_state(pre2, post2, "second reload")
    expect_eq(count("Network", 20, 6, 20, 10), 5, "the road of the second session is not in the second save")
    expect_eq(count("Network", 0, 0, 63, 63), whole + 5, "network cells of the city after the second reload")
    expect_eq(snapnum(post2, "net0"), roads + 5, "road cells after the second reload")
    leave_city()
  end)

  case("regress.sat_07_save_load_state_invariants.port_save_reload_and_records", function()
    if not (port_has("save_reload_same") and port_has("invariants")) then return skip("port only") end
    local name = "SatSaveRecords"
    if not town(name) then return end
    if not run_months(1, 2, "g") then return end
    local pre = look("pre")
    local rates0, flags0 = settings()
    -- One kernel reload of the grown, paused town. The save -> reload -> save record comparison
    -- (check_invariants{save=true}) is left to mega_16/mega_25, where port_skips.txt files its known differences
    -- (B0567 B0568 B0569); here the reload must give the same dump and keep the hand-set state, and the town
    -- must be consistent on both sides of it.
    expect_eq(check_invariants(), true, "the city's invariants before the kernel's reload")
    expect_eq(expect_save_reload_same(), true, "the kernel's save -> reload -> same dump check")
    local post = look("post")
    same_state(pre, post, "kernel reload")
    local rates1, flags1 = settings()
    expect_eq(rates1, rates0, "the tax rates changed over the kernel's reload")
    expect_eq(flags1, flags0, "the ordinance flags changed over the kernel's reload")
    expect_eq(check_invariants(), true, "the city's invariants after the kernel's reload")
    leave_city()
  end)
end)
