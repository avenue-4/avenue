-- scenarios/regress/mega_11_landmark_skyline_plop.lua: Plops 8+ huge lots on a developed downtown, sweeps 5 zoom levels and rotations while drawing; 2 months.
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

MG.run("mega_11_landmark_skyline_plop", function()
  if not MG.city() then return end
  MG.grid({ road = "Avenue", plants = { "coal", "gas" }, zone = function(i, j) if i < 4 then return 6 end return 3 end })
  MG.months(1, "pre")
  local big = { "Grand", "MainCityLibrary", "ScienceHistoryArtMuseum", "CityCollege", "large-high-school",
    "DeluxePrecinct", "LargeMedicalCenter", "solar", "Up4x4_HydrogenPowerPlant", "Up4x5_Nuclear", "PassengerRailStation",
    "Parkinglot" }
  local n = MG.civic(big, { z = 48 })
  value("landmarks.placed", n)
  -- Some of the 12 landmark roles are too big for the row or missing from the catalog: a third must still go in.
  MG.soft(n >= 4, "big_lots_placed")
  local lvl = 1
  while lvl <= 5 do
    call("Zoom" .. lvl)
    frames(5)
    local r = 1
    while r <= 4 do
      call("RotateCW")
      frames(5)
      r = r + 1
    end
    lvl = lvl + 1
  end
  call("ZoomOut")
  frames(5)
  expect(in_city(), "left the city while zooming")
  call("SimSpeedFast")
  local f = 0
  while f < 120 do
    frames(10)
    f = f + 10
    if math.mod(f, 40) == 0 then call("ZoomIn") end
  end
  call("SimSpeedPause")
  MG.months(1, "post")
  check_invariants()
  MG.close()
 end)

finish()
