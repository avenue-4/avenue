-- scenarios/regress/sat_08_win32_mac_mode_invariants.lua: what must hold identically whichever release the run
-- behaves like (the Mac build, or the Windows 32-bit parity mode of `--win32-parity` / AVENUE_WIN32_PARITY=1).
--   mode_query_matches_the_launch: sc4test.platform_mode() answers "mac" or "win32", and the one the launch asked for;
--   money_arithmetic_is_exact: zones, bonds, deposits and a bulldozing change the treasury by exactly their price;
--   calendar_and_pause_arithmetic: the date starts in January 2000, a paused city keeps it, every month adds one;
--   network_counts_and_reload: roads, rail and pipe leave exactly the cells that were laid, and a save/reload keeps
--     the treasury, the date and the counts.
-- Behaviour: costs, calendar steps, network cell counts and save files are plain arithmetic of the game's tables;
--   only the C library's random numbers differ between the two releases, and a deterministic run (the test
--   harness) uses the same generator in both, so none of the numbers below may depend on the mode.
-- Why: the owner asked that the Windows 32-bit mode agree with the Mac recordings in the `diff` suite; this
--   scenario checks the same numbers in whichever mode the runner started. The prices are those of the original
--   (evidence/original-snapshots/demolish_matrix.*.txt, adv_economy_bankruptcy.*.txt, net_rail_mono_a.*.txt).
-- Port only (platform_mode, the funds and the dump are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_08
--      cargo test --release -p av-test --test scenarios -- regress.sat_08 --win32-parity
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The mode the run reports, "mac" or "win32" (nil when the kernel has no such query).
local function mode()
  return port("platform_mode")
end

-- SimSpeedPause is a toggle, and play_new_city sends it twice, so the city it opens may still run. A speed command
-- always resumes, which makes the pair end paused whatever the state was.
local function pause()
  call("SimSpeedSlow")
  call("SimSpeedPause")
end

-- A fresh paused Timbuktu city with no budget guard (bonds would be a second thing to count).
local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.debt = true
  PLAY.speed = argval("speed", "fast")
  value("mode", tostring(mode()))
  return true
end

main(function()
  case("regress.sat_08_win32_mac_mode_invariants.mode_query_matches_the_launch", function()
    if not port_has("platform_mode") then
      expect(false, "the test kernel has no sc4test.platform_mode query")
      return
    end
    local pm = mode()
    value("platform_mode", tostring(pm))
    expect(pm == "mac" or pm == "win32", "platform_mode answered " .. tostring(pm))
    expect_eq(sc4test.binary, "port", "the binary the scenario runs on")
    -- What the launch asked for: AVENUE_WIN32_PARITY=1 (the runner's --win32-parity sets it for every worker).
    if os.getenv then
      local env = os.getenv("AVENUE_WIN32_PARITY")
      value("env.AVENUE_WIN32_PARITY", tostring(env))
      if env == "1" then
        expect_eq(pm, "win32", "the mode with AVENUE_WIN32_PARITY=1")
      elseif env == nil or env == "" or env == "0" then
        expect_eq(pm, "mac", "the mode without AVENUE_WIN32_PARITY")
      end
    else
      value("env.AVENUE_WIN32_PARITY", "os.getenv is not available to scripts")
    end
    -- The answer is stable: the same string a frame later and inside a city.
    frames(2)
    expect_eq(mode(), pm, "platform_mode changed between two reads")
    if not fresh() then return end
    expect_eq(mode(), pm, "platform_mode changed when a city opened")
    leave_city()
  end)

  case("regress.sat_08_win32_mac_mode_invariants.money_arithmetic_is_exact", function()
    if not port_has("funds") then return skip("port only: the funds are the test kernel's") end
    if not fresh() then return end
    local f0 = play_funds()
    -- Zones: ten per residential or commercial cell, twenty per light-industry cell, charged at once.
    local st, cost = costed("PlaceZone", 1, 12, 6, 15, 17)
    expect_eq(st, 0, "PlaceZone residential")
    expect_eq(cost, 48 * 10, "residential zone, 4 x 12 cells")
    st, cost = costed("PlaceZone", 4, 12, 24, 15, 31)
    expect_eq(st, 0, "PlaceZone commercial")
    expect_eq(cost, 32 * 10, "commercial zone, 4 x 8 cells")
    st, cost = costed("PlaceZone", 8, 7, 6, 10, 28)
    expect_eq(st, 0, "PlaceZone industrial")
    expect_eq(cost, 92 * 20, "industrial zone, 4 x 23 cells")
    expect_eq(f0 - play_funds(), 480 + 320 + 1840, "funds taken by the three zones")

    -- Bonds and deposits: the funds rise by exactly the amount, the debt by the bonds.
    local f1 = play_funds()
    local ok, borrowed = port("bond", 10000)
    expect_eq(ok, true, "the first bond was granted")
    expect_eq(borrowed, 10000, "borrowed after the first bond")
    expect_eq(play_funds() - f1, 10000, "funds gained by the first bond")
    ok, borrowed = port("bond", 10000)
    expect_eq(ok, true, "the second bond was granted")
    expect_eq(borrowed, 20000, "borrowed after the second bond")
    expect_eq(play_funds() - f1, 20000, "funds gained by the two bonds")
    local f2 = play_funds()
    expect_eq(port("deposit", 5000), true, "the deposit was accepted")
    expect_eq(play_funds() - f2, 5000, "funds gained by the deposit")

    -- The Demolish command answers a cost and takes nothing: a road piece, then the rest of the road.
    expect_eq(call("PlaceNetwork", "Road", 11, 6, 11, 40, false), 0, "PlaceNetwork road")
    frames(2)
    expect_eq(count("Network", 11, 6, 11, 40), 35, "road cells laid")
    local f3 = play_funds()
    uncharged("Demolish", 11, 30, 11, 36, "None")
    frames(3)
    expect_eq(play_funds(), f3, "funds after demolishing seven road cells")
    expect_eq(count("Network", 11, 30, 11, 36), 0, "road cells left in the demolished stretch")
    expect_eq(count("Network", 11, 6, 11, 40), 28, "road cells left on the road")
    leave_city()
  end)

  case("regress.sat_08_win32_mac_mode_invariants.calendar_and_pause_arithmetic", function()
    if not port_has("dump") then return skip("port only: the date is read from the state dump") end
    if not fresh() then return end
    -- Paused for certain before any frame is counted, so the date can only move under advance_month.
    pause()
    frames(2)
    local y, m, d = sim_date()
    expect_eq(y, 2000, "the year of a new city")
    expect_eq(m, 1, "the month of a new city")
    local start = y * 12 + m
    -- A paused city keeps its date.
    local day0 = sim_day()
    frames(120)
    expect_eq(sim_day(), day0, "the date moved in a paused city")
    local k = 1
    while k <= 3 do
      if not advance_month() then return fail_at(1, "the date did not move in month " .. k) end
      local y2, m2, d2 = sim_date()
      expect_eq(y2 * 12 + m2, start + k, "calendar month index after " .. k .. " month(s)")
      expect_eq(d2, 10, "day of the month a month step stops at")
      local s = snapshot("m" .. k)
      expect_eq(s.date, string.format("%04d-%02d-%02d", y2, m2, d2), "the dump's date after month " .. k)
      local before = sim_day()
      frames(60)
      expect_eq(sim_day(), before, "the date moved while the city was paused after month " .. k)
      k = k + 1
    end
    leave_city()
  end)

  case("regress.sat_08_win32_mac_mode_invariants.network_counts_and_reload", function()
    if not (port_has("dump") and port_has("save_reload_same")) then return skip("port only") end
    if not fresh() then return end
    step_net("Road", 11, 6, 11, 40, "road")
    step_net("Rail", 20, 6, 20, 20, "rail")
    step_net("Pipe", 16, 6, 16, 12, "pipe")
    expect_eq(count("Network", 11, 6, 11, 40), 35, "road cells laid")
    expect_eq(count("Network", 20, 6, 20, 20), 15, "rail cells laid")
    local s = snapshot("laid")
    expect_eq(snapnum(s, "net0"), 35, "road cells in the dump")
    expect_eq(snapnum(s, "net1"), 15, "rail cells in the dump")
    expect_eq(snapnum(s, "net4"), 7, "pipe cells in the dump")
    expect_eq(snapnum(s, "net7") + snapnum(s, "net8") + snapnum(s, "net9"), 0, "other transit cells in the dump")
    local f = play_funds()
    expect_eq(expect_save_reload_same(), true, "the kernel's save -> reload -> same dump check")
    local after = snapshot("reloaded")
    expect_eq(snapnum(after, "net0"), 35, "road cells after the reload")
    expect_eq(snapnum(after, "net1"), 15, "rail cells after the reload")
    expect_eq(snapnum(after, "net4"), 7, "pipe cells after the reload")
    expect_eq(play_funds(), f, "funds after the reload")
    expect_eq(after.date, s.date, "the date after the reload")
    leave_city()
  end)
end)
