-- scenarios/regress/soak_draw_city.lua: B0304's soak. The shipped founded city London/Kensington
-- (traffic, automata, model-based particle effects) runs at SimSpeedFast while the game draws
-- every frame (cSC43DRender::DrawDynamicView -> cS3DModelInstance::Draw 0x1000d90e4 ->
-- SC4DrawContext::RenderModelInstance 0x100774ad0) through the null render sink, for several
-- minutes of wall clock. The crash it guards: an animated model's mesh slot that only borrowed
-- its vertex array, which cS3DModelProcessor (SetModel 0x100165b52) then released once too many,
-- so a later instance of the model drew a freed array (SIGTRAP in res_mesh_of after 1-2 minutes
-- in the owner's game). The original draws the city for hours, so the check is only "still in
-- the city, the date moved, no crash"; a crash is the worker dying, which fails the case. At the
-- default zoom nothing animated is drawn (measured: 300 s of the game drew no animated model),
-- so the camera zooms in and walks (run_for).
-- Arguments: minutes:<n> (default 4) wall-clock minutes, one case each (the runner's per-case
-- timeout restarts at every case); city:<name> (default Kensington), region:<name> (London).
--
-- B0308: the soak checks that vehicle automata exist while the city is drawn (a soak without them
-- never reaches the animated-vehicle draw path B0304 crashed on). Their maximum is the tuning
-- count times the render property maxVehiclePct (cSC4VehicleManager::HandleRenderPropertiesChanged
-- 0x1000da8b6), which the Graphics Rules' CarsSims option sets: $Low is 0. The port's display
-- answered 0 MB of video memory (MacDisplay::GetVideoMemoryInfo 0x10063fd16 never answers below
-- 16), so on a first run (every test kernel) "Recommend Software" chose the software rule and
-- CarsSims Low. It runs in the kernel's wall-clock mode (the marker line below, runner.rs
-- wants_wallclock), the game's real-time pacing. Port-only checks under sc4test.
-- sc4test: wallclock

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

-- The camera moves the way a player looks around, so the close-zoom models (automata, their
-- lights, the animated props and effects) are created, drawn and destroyed again and again:
-- one scroll step every 2 s (four steps per side of a square), a rotation every 8 steps, and
-- Zoom3 / Zoom4 every 5 steps (View3DWin's commands: Zoom3 0x6a935cc4, Zoom4 0x6a935cc7,
-- RotateCW 0x6a935cc9 and the Scroll*Once ones).
local WALK = { "ScrollRightOnce", "ScrollDownOnce", "ScrollLeftOnce", "ScrollUpOnce" }
local step = 0
-- The most vehicle automata seen at once (sc4test.automata) in the current minute and over the
-- soak. Sampling starts 10 s after entering: the automata the save file holds are read with the
-- city and, with a maximum of 0, removed by SetMaxCount (0x100102580) a few frames later
-- (measured: 200 right after the load, 0 for the rest of the minute before the fix).
local veh_max, veh_minute = 0, 0
local entered_at = nil

local function sample_vehicles()
  if not sc4test or not entered_at or os.difftime(os.time(), entered_at) < 10 then return end
  local v = sc4test.automata()
  if v and v > veh_minute then veh_minute = v end
  if v and v > veh_max then veh_max = v end
end

-- Frames for about `secs` wall-clock seconds; the number of frames run.
local function run_for(secs)
  local t0 = os.time()
  local last = -1
  local n = 0
  while os.difftime(os.time(), t0) < secs do
    frames(10)
    n = n + 10
    if not in_city() then break end
    sample_vehicles()
    local t = os.difftime(os.time(), t0)
    if t ~= last and math.mod(t, 2) == 0 then
      last = t
      step = step + 1
      call(WALK[math.mod(math.floor(step / 4), 4) + 1])
      if math.mod(step, 8) == 0 then call("RotateCW") end
      if math.mod(step, 5) == 0 then
        if math.mod(step, 10) == 0 then call("Zoom4") else call("Zoom3") end
      end
    end
  end
  return n
end

main(function()
  local region = argval("region", "London")
  local city = argval("city", "Kensington")
  local minutes = argnum("minutes", 4)
  local entered = false
  case("soak.enter", function()
    if not expect(open_region(region), "no region " .. region) then return end
    if not expect(enter_city(city, "any"), "cannot enter " .. city) then return end
    if not expect(in_city(), "not in the city after entering " .. city) then return end
    -- A city is loaded: it has a date and a size, and the speed and zoom commands are accepted.
    expect(sim_day() ~= nil, "the entered city has no simulation date")
    local st, w, h = call("GetCitySize")
    expect(st == 0 and type(w) == "number" and w > 0 and type(h) == "number" and h > 0,
      "the entered city has no size")
    must("SimSpeedFast")
    must("Zoom4")
    expect(in_city(), "left the city after the speed and zoom commands")
    entered = true
    entered_at = os.time()
  end)
  if not entered then return end
  local d_start = sim_day()
  for i = 1, minutes do
    case("soak.minute" .. i, function()
      local d0 = sim_day()
      local draws0 = port("draws")
      veh_minute = 0
      local n = run_for(60)
      value("frames", n)
      if sc4test then
        value("vehicles", sc4test.automata())
        value("vehicles_max", veh_minute)
        expect(veh_minute > 0, "no vehicle automaton spawned in the minute (B0308)")
        local draws1 = port("draws")
        if draws0 and draws1 then
          value("draws", draws1 - draws0)
          expect(draws1 > draws0, "no draw reached the render sink in a minute in the city")
        end
      end
      expect(in_city(), "left the city while drawing")
      local d1 = sim_day()
      if d0 and d1 then value("days", d1 - d0) end
    end)
  end
  case("soak.end", function()
    local d = sim_day()
    expect(d ~= nil and d_start ~= nil and d > d_start, "the date did not move over the soak")
    if d and d_start then value("days_total", d - d_start) end
    if sc4test then value("vehicles_max", veh_max) end
    must("SimSpeedPause")
    leave_city()
  end)
end)
