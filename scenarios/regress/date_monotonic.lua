-- scenarios/regress/date_monotonic.lua: B0281. In the wall-clock mode of the test kernel the
-- shipped founded city London/Kensington runs while the player changes speed, pauses, zooms,
-- rotates, scrolls and zones; the simulation date is sampled every frame.
--
-- Behaviour: cSC4Simulator::SimulateTimePassage (0x1001f05d6) only ever adds one day to the date
-- (cGZDate::operator++ 0x10003f002), so the day number never goes back. While the simulation
-- is neither paused nor hidden-paused it advances at the chosen speed: one day per +0x128
-- threshold of the day timer at turtle/llama, as fast as the loop allows at cheetah. A camera move
-- hidden-pauses the simulation for +0x264 = 2000 ms (cSC4View3DWin::DoTemporarySimHiddenPause
-- 0x1007819e0, resumed in GZPaint 0x100781590), so a stall longer than that while unpaused is a bug.
-- Arguments: seconds:<n> per phase (default 6).
-- sc4test: wallclock

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

local function now()
  if sc4test and sc4test.wall then return sc4test.wall() end
  return os.time()
end

main(function()
  case("regress.date_monotonic", function()
    local secs = argnum("seconds", 6)
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    local last = sim_day()
    local back, max_stall, stall_phase, total = 0, 0, "", 0
    -- Runs `secs` seconds of frames, `act` once before; `paused` phases do not count stalls.
    local function phase(name, act, paused, each)
      if act then act() end
      local t0 = now()
      local t_last = t0
      local d0 = sim_day()
      while now() - t0 < secs do
        if each then each() end
        frames(1)
        local d = sim_day()
        if d == nil then break end
        if d < last then
          back = back + 1
          value("back_" .. name, last .. "->" .. d)
        end
        if d ~= last then
          t_last = now()
        elseif not paused and now() - t_last > max_stall then
          max_stall = now() - t_last
          stall_phase = name
        end
        last = d
      end
      if d0 and last then
        value("days_" .. name, last - d0)
        total = total + (last - d0)
      end
    end
    phase("slow", function() must("SimSpeedSlow") end)
    phase("medium", function() must("SimSpeedMedium") end)
    phase("fast", function() must("SimSpeedFast") end)
    phase("pause", function() must("SimSpeedPause") end, true)
    phase("resume", function() must("SimSpeedMedium") end)
    phase("zoom", function() call("ZoomIn") call("ZoomOut") call("RotateCW") end)
    phase("zone", function() call("PlaceZone", 1, 30, 30, 33, 33) end)
    phase("save", function() call("SaveCity") end)
    if sc4test and sc4test.mouse then
      -- The cursor moving over the middle of the view every frame (hover, no button).
      local i = 0
      local function hover() i = i + 1 sc4test.mouse(400 + math.mod(i * 7, 200), 300 + math.mod(i * 5, 150)) end
      phase("hover", nil, false, hover)
      phase("query", function() call("Cancel") sc4test.mouse(500, 350) sc4test.map_click(32, 32, "left") end)
    end
    phase("after", nil)
    value("backwards", back)
    value("max_stall_s", string.format("%.2f", max_stall))
    value("stall_phase", stall_phase)
    expect(back == 0, "the date went back " .. back .. " times")
    expect(max_stall < 3.5, string.format("the date stalled %.2f s unpaused (%s)", max_stall, stall_phase))
    must("SimSpeedPause")
    leave_city()
  end)
end)
