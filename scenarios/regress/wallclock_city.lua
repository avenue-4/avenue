-- scenarios/regress/wallclock_city.lua: B0311. In the wall-clock mode of the test kernel the
-- shipped founded city London/Kensington loads and keeps simulating for `seconds:` (default 20)
-- seconds of real time.
--
-- Behaviour: cSC4Simulator::OnTick (0x1001f0b22, SC4Simulator.cpp:815) loops SimulateTimePassage,
-- SimulateAgents and SimulateIdleTime until its +0x258 cRZTimer reaches maxMillisecondsPerTick
-- (15 ms or more). In the game the wall clock moves while that loop runs, so each OnTick ends after
-- about 15 ms. The B0311 hang: the wall-clock mode still ran the game on the kernel's virtual
-- clock, which only moves between frames, so the first OnTick after the load never returned.
-- In the original nothing to compare: the game always reads the real clock.
-- Arguments: seconds:<n> (default 20).
-- sc4test: wallclock

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("regress.wallclock_city", function()
    local secs = argnum("seconds", 20)
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedFast")
    local d0 = sim_day()
    local t0 = os.time()
    local n = 0
    while os.difftime(os.time(), t0) < secs do
      frames(10)
      n = n + 10
      if not in_city() then break end
    end
    value("frames", n)
    expect(in_city(), "left the city")
    local d1 = sim_day()
    expect(d0 ~= nil and d1 ~= nil and d1 > d0, "the date did not move in " .. secs .. " s of wall clock")
    if d0 and d1 then value("days", d1 - d0) end
    if sc4test then
      -- The real platform clock: no virtual clock, so no step reads to count.
      expect(sc4test.clock_reads() == nil, "the wall-clock mode still runs on the virtual clock")
    end
    must("SimSpeedPause")
    leave_city()
  end)
end)
