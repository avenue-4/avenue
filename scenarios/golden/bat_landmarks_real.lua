-- scenarios/golden/bat_landmarks_real.lua: three REAL community BAT landmarks (Brandenburg Gate,
-- Adler Planetarium, Nam Dae Moon) plopped in a new small Timbuktu tile, in the original and in the
-- port (tools/sc4golden.py). The lots come from the user's Plugins folder (SC4_TEST_PLUGINS_DIR on
-- the port, the copied Plugins of the oracle run); the S3D models, FSH textures and night lights
-- are the ones the plugin ships. Without the plugins PlaceLot answers an error for each lot: the
-- scenario then records "bats absent" and still shoots the empty city, so a vanilla run passes.
-- With `require_bats` every lot MUST place (status 0) and add a building occupant. Paused. Shots:
--   bats-day-z4    second closest zoom, the three landmarks and the roads, daylight
--   bats-day-z5    closest zoom on the middle landmark
--   bats-rotated   second closest zoom after one RotateCW
--   bats-night-z4  the first view again at night (EnableNightOnly), the landmarks' lit windows
-- Arguments: those of the prelude, plus `require_bats`.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")
use("play")

-- Lot configuration IIDs and footprints (w x d cells) read from the three plugin .dat files.
local LOTS = {
  { name = "Adler Planetarium", id = tonumber("8c9fb724", 16), w = 6, d = 6, x = 12, z = 22 },
  { name = "Brandenburg Gate", id = tonumber("ab5e1192", 16), w = 5, d = 7, x = 28, z = 19 },
  { name = "Nam Dae Moon", id = tonumber("8af9d28c", 16), w = 4, d = 4, x = 43, z = 24 },
}
local ROAD_Z = 30
local LOOK_X, LOOK_Z = 30, 25      -- the middle of the row of landmarks
local CLOSE_X, CLOSE_Z = 30, 24    -- the Brandenburg Gate

local function shot(name)
  frames(30)
  value("shot_" .. name, port("shot", name))
  frames(2)
end

local function look(x, z)
  call("SetViewTarget", "cell", x, z)
  frames(5)
end

main(function()
  case("golden.bat_landmarks_real", function()
    local require_bats = argval("require_bats", nil) ~= nil
    if not play_new_city("Timbuktu", "small") then return end
    port("deposit", 50000000)
    sc4test.mouse(1000, 20)

    -- Roads: the row below the landmarks and a cross street down from its middle.
    local st = call("PlaceNetwork", "Road", 6, ROAD_Z, 58, ROAD_Z, false)
    value("road.row", tostring(st))
    frames(3)
    st = call("PlaceNetwork", "Road", 36, ROAD_Z, 36, 46, false)
    value("road.cross", tostring(st))
    frames(3)

    -- The landmarks.
    local placed = 0
    local i = 1
    while LOTS[i] do
      local l = LOTS[i]
      local before = count("Building", l.x, l.z, l.x + l.w, l.z + l.d) or 0
      local pst = call("PlaceLot", l.id, l.x + math.floor(l.w / 2), l.z + math.floor(l.d / 2), 0, false, false)
      frames(5)
      local after = count("Building", l.x, l.z, l.x + l.w, l.z + l.d) or 0
      value("lot." .. l.name, tostring(pst) .. " buildings " .. before .. "->" .. after)
      if pst == 0 then placed = placed + 1 end
      if require_bats then
        expect_eq(pst, 0, "PlaceLot " .. l.name)
        expect(after > before, l.name .. " added no building occupant")
      end
      i = i + 1
    end
    value("bats.placed", placed)
    if placed == 0 then value("bats", "absent (plugins not installed)") end

    for _ = 1, 5 do call("ZoomIn") frames(3) end
    call("ZoomOut")
    look(LOOK_X, LOOK_Z)
    call("EnableDayOnly")
    frames(10)
    shot("bats-day-z4")

    call("ZoomIn")
    look(CLOSE_X, CLOSE_Z)
    shot("bats-day-z5")
    call("ZoomOut")

    call("RotateCW")
    look(LOOK_X, LOOK_Z)
    shot("bats-rotated")
    call("RotateCCW")
    look(LOOK_X, LOOK_Z)

    call("EnableNightOnly")
    frames(30)
    shot("bats-night-z4")
    call("EnableDayAndNight")
    frames(2)
    leave_city()
  end)
end)
