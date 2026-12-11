-- scenarios/gen/lots.lua: PlaceLot over a list of lot configurations, one per case.
-- In the port the list is every lot the LotConfigurationManager holds (sc4test.lot_ids(), hundreds);
-- the original has no command that enumerates them, so it uses the 46 power, water, civic and
-- transit-utility lots below. Those are lot configuration exemplars (exemplar type property 0x10 =
-- 0x10; the instance is the lot IID, property 0x20 the name) read from SimCity_1.dat and EP1.dat of
-- the installed game; the footprint comes from the name.
-- Command form (public command documentation, facts only: https://github.com/0xC0000054/sc4-game-command-documentation/blob/main/commands/Maxis/AppCommands.md):
--   PlaceLot <lot exemplar IID> <cell x> <cell z> <facing> <use plop effects> <unknown bool>,
--   facing 0..3 = North, East, South, West; the last bool is required but likely unused.
-- In the binary (0x100707ab1) the facing is the Sint32 of parameter 3 (the string "West" gives 0:
-- the original's bug), parameter 4 goes to cSC4ViewInputControlPlaceLot::PlaceLot and parameter 5
-- only picks between two identical calls. The cases cycle the facing 0..3 over the list (case i:
-- (i - 1) mod 4), plop effects off.
-- Each case: status, buildings in the footprint (a status of 0 does not prove the lot exists, per
-- OpenSC4 docs/ops/lua-commands.md), 30 days unpaused when the date is readable (days:<n>),
-- then Demolish of the footprint and (invariant 5) no building left.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")

-- { lot IID (hex), exemplar name }
local LOTS = {
  { "6bb942d7", "CV1x1_PoliceKiosk" },
  { "a9dd1e4c", "CV1x2_2engineStationHouse" },
  { "2a2735a0", "CV1x2_UrgentCareClinic_0311" },
  { "0a272f52", "CV2x2_SmallLibrary_0319" },
  { "aa2849ce", "CV2x3_ScienceHistoryArtMuseum_031D" },
  { "69de426b", "CV3X2_4carLocalPrecinct" },
  { "01000007", "CV3x2_4engineStationHouse_030B lot" },
  { "89dd094e", "CV3x3_K-8SmallSchool_0314" },
  { "01000005", "CV3x4_36carLocalPrecinct_030F" },
  { "2baa5c1e", "CV3x4_DeluxePrecinct" },
  { "01000003", "CV3x4_Jail_0337" },
  { "ea273867", "CV3x4_LargeMedicalCenter_0313" },
  { "ea27308d", "CV3x4_MainCityLibrary_031B" },
  { "4bafbfc1", "CV3x4_larger_elementary_school" },
  { "ebf9946e", "CV4x15_DeluxeFireStation" },
  { "4a2af441", "CV4x3_9-12LargeSchool_0317" },
  { "4a2829d1", "CV4x4_CityCollege_031C" },
  { "0bb9376a", "CV4x6_large-high-school" },
  { "04000002", "U3x2_Recycling Center" },
  { "8a32e4cb", "Up2x1_WindPower" },
  { "02000002", "Up4x4_CoalPowerPlant" },
  { "8a32e5d5", "Up4x4_HydrogenPowerPlant" },
  { "0a32dbff", "Up4x4_NaturalGasPowerPlant" },
  { "02000003", "Up4x4_OilPowerPlant" },
  { "04000003", "Up4x4_Waste to Energy" },
  { "02000001", "Up4x5_NuclearPowerPlant" },
  { "ca32df6d", "Up6x6_SolarPowerPlant" },
  { "05000001", "Utils12x4_BusStation_035A" },
  { "4bafba9f", "Utils1x1_LightRailStation_0359" },
  { "05000002", "Utils1x1_SubwayStation_0359" },
  { "ebf9a440", "Utils1x1_TollBooth_road" },
  { "8bd88057", "Utils1x2_passengerferry" },
  { "abf9a45c", "Utils2x1_TollBooth_avenue" },
  { "2bf9b222", "Utils2x1_TollBooth_groundhighway" },
  { "8bf9b356", "Utils2x1_TollBooth_raisedhighway" },
  { "6a8a358f", "Utils2x2_PassengerRailStation_035B" },
  { "ebfb01d2", "Utils3x1_MonorailStation" },
  { "6a3855d4", "Utils3x2_FreightRailStation_035C" },
  { "ec0c4bd1", "Utils3x3_Parkinglot" },
  { "0b96ae64", "Utils3x3_ferry_terminal" },
  { "cbf3412d", "Utils4x1_LightRailSubway" },
  { "8c070c38", "Utils5x5_GrandRailStation_8c070c38" },
  { "abafac26", "Uw1x1_LargeWaterPumpingStation" },
  { "03000001", "Uw1x1_Water Tower" },
  { "03000002", "Uw1x1_WaterPumpingStation" },
  { "04000004", "Uw3x5_WaterPurificationPlant" },
}

local X, Z = 20, 20

-- WxD from an exemplar name such as "Up4x4_CoalPowerPlant"; 1x1 when it has none.
local function footprint(name)
  local _, _, w, d = string.find(name, "(%d+)[xX](%d+)")
  return tonumber(w) or 1, tonumber(d) or 1
end

-- What the original answers for the port's lot cases that do not place a building (same lot id,
-- facing, anchor 20,20 and new small tile), by case name. Status 2 (B0292): 0b96ae64.f0,
-- 4a52917d.f3, 4a63f3c1.f2, 4bf9c846.f2 (.tasks/diff/lots4b/original/*/steps.txt step 8
-- `PlaceLot ... -> 2`), 6a63633b.f3, 8a63f610.f2, 8bd88057.f0, cc096cc8.f3 (.tasks/step4/
-- triage-original/lots.*/steps.txt step 7, 2026-11-18). Status 0 and no building (B0293):
-- ebf9a440.f3, the road toll booth, with no road to sit on (same run, `buildings 0`).
local REFUSED = {
  ["0b96ae64.f0"] = true, ["4a52917d.f3"] = true, ["4a63f3c1.f2"] = true, ["4bf9c846.f2"] = true,
  ["6a63633b.f3"] = true, ["8a63f610.f2"] = true, ["8bd88057.f0"] = true, ["cc096cc8.f3"] = true,
}
local NO_BUILDING = { ["ebf9a440.f3"] = true }

local function run_case(c)
  -- The lot may grow from (X, Z) along either axis depending on the facing: check the square of
  -- its longer side on every side of the anchor.
  local side = math.max(c.w, c.d)
  local x1, z1, x2, z2 = X - side - 1, Z - side - 1, X + side, Z + side
  value("facing", c.facing)
  local st = call("PlaceLot", c.id, X, Z, c.facing, false, false)
  value("status", st)
  local want = 0
  if REFUSED[c.name] then want = 2 end
  expect_eq(st, want, "PlaceLot " .. c.label)
  frames(5)
  local n = count("Building", x1, z1, x2, z2)
  value("buildings", n)
  if REFUSED[c.name] or NO_BUILDING[c.name] then
    expect_eq(n or 0, 0, "buildings of a lot the original does not build")
  elseif st == 0 then
    expect((n or 0) >= 1, "status 0 but no building in the footprint")
  end
  local d = argnum("days", 30)
  if d > 0 and sim_day() ~= nil then
    call("SimSpeedFast")
    days(d)
    call("SimSpeedPause")
  end
  uncharged("Demolish", x1, z1, x2, z2, "None")
  frames(5)
  local left = count("Building", x1, z1, x2, z2)
  value("left", left)
  expect_eq(left, 0, "buildings left after Demolish")
end

local function build_cases()
  local cases = {}
  local ids = nil
  if sc4test then ids = port("lot_ids") end
  if ids then
    local i = 1
    while ids[i] do
      local id = ids[i]
      local f = math.mod(i - 1, 4)
      table.insert(cases, { name = string.format("%08x.f%d", id, f), label = string.format("0x%08x facing %d", id, f), id = id, facing = f, w = 16, d = 16, run = run_case })
      i = i + 1
    end
  else
    local i = 1
    while LOTS[i] do
      local hex, name = LOTS[i][1], LOTS[i][2]
      local w, d = footprint(name)
      local f = math.mod(i - 1, 4)
      table.insert(cases, { name = hex .. "." .. name .. ".f" .. f, label = "0x" .. hex .. " " .. name .. " facing " .. f, id = tonumber(hex, 16), facing = f, w = w, d = d, run = run_case })
      i = i + 1
    end
  end
  return cases
end

main(function()
  run_family("lots", build_cases())
end)
