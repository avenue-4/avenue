-- scenarios/regress/mega_13_big_city_zoom_pan_perf.lua: Pans quadrants and sweeps zoom 1-5 and rotations while the simulation runs fast; records timings.
-- Lua 5.0 only; the MG.* harness is scenarios/lua/mega.lua (tolerant placement wrappers; every MG.soft claim is an
-- expect, plus the date, NaN, crash and city invariants checks).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("mega")

MG.run("mega_13_big_city_zoom_pan_perf", function()
  local ok, why = MG.load_big()
  if not ok then
    note("fixture unavailable (" .. tostring(why) .. "): growing a dense metropolis instead")
    if not MG.city() then return end
    MG.grid({ plants = { "coal", "coal", "gas" }, zone = MG.mixed_zone })
    MG.civic()
    MG.months(2, "grow")
  end
  local function now()
    if sc4test and sc4test.wall then return sc4test.wall() end
    return os.time()
  end
  local function phase(name, act, nframes)
    local d0 = sim_day()
    local t0 = now()
    local f = 0
    while f < nframes do
      if act then act(f) end
      frames(5)
      f = f + 5
      if not in_city() then fail_at(1, "left the city in phase " .. name) return false end
    end
    local d1 = sim_day()
    value("phase." .. name .. ".frames", f)
    value("phase." .. name .. ".wall", now() - t0)
    if d0 and d1 then
      value("phase." .. name .. ".days", d1 - d0)
      expect(d1 >= d0, "date went backwards in " .. name)
    end
    return true
  end
  call("SimSpeedFast")
  local pans = { "ScrollRightOnce", "ScrollDownOnce", "ScrollLeftOnce", "ScrollUpOnce" }
  local q = 1
  while q <= 4 do
    local cmd = pans[q]
    phase("pan" .. q, function(f) call(cmd) end, 30)
    q = q + 1
  end
  local lvl = 1
  while lvl <= 5 do
    phase("zoom_up" .. lvl, function(f) if f == 0 then call("Zoom" .. lvl) end end, 15)
    lvl = lvl + 1
  end
  lvl = 4
  while lvl >= 1 do
    phase("zoom_down" .. lvl, function(f) if f == 0 then call("Zoom" .. lvl) end end, 15)
    lvl = lvl - 1
  end
  local r = 0
  while r < 4 do
    phase("rotate" .. r, function(f) if f == 0 then call("RotateCW") end end, 15)
    r = r + 1
  end
  call("SimSpeedPause")
  MG.record(snapshot("end"))
  MG.close()
  MG.unstage()
 end)

finish()
