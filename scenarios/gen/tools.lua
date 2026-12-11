-- scenarios/gen/tools.lua: every tool selector View3DWin registers (the `...Tool` entries of its
-- command table, cSC4View3DWin registration list; each name is also a string in the original
-- binary). 45 cases, all in one city (reset:once by default; reset:each to isolate them).
-- Each case: select (status 0), a few frames, the input control's class (port), then Cancel and no
-- tool left (port).
--
-- No drag (PlaceNetwork ... true, ImplementGUIDragOperation 0x1007082ec): that route crashes the
-- original. Its "GZWinGenerateInputEvent cursorKey down left" sends the mouse message to the
-- cGZWinCommandSystemSupport input target (+0x40), which only the constructor writes, with 0
-- (0x1007032a0); GenerateInputEvent dereferences it without a test (0x1007068be/0x1007068c2).
-- The port aborts there as well (crates/sc4lib/src/command_support.rs send_input).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")

local TOOLS = {
  "QueryTool", "TrafficQueryTool",
  "ZoneLowResidentialTool", "ZoneMediumResidentialTool", "ZoneHighResidentialTool",
  "ZoneLowCommercialTool", "ZoneMediumCommercialTool", "ZoneHighCommercialTool",
  "ZoneAgriculturalTool", "ZoneMediumIndustrialTool", "ZoneHighIndustrialTool", "ZoneLandfillTool",
  "DeZoneTool", "DemolishTool", "DispatchFireTool", "DispatchPoliceTool",
  "RoadTool", "StreetTool", "HighwayTool", "AvenueTool", "PlaceBusStopTool", "RailTool",
  "LightRailTool", "PlacePassengerDepotTool", "PlaceFreightDepotTool", "PlaceLightRailStationTool",
  "SubwayTool", "PlaceSubwayStationTool", "PowerLinesTool", "PipesTool",
  "PlaceSmallPoliceStationTool", "PlaceLargePoliceStationTool", "PlacePoliceKioskTool", "PlaceJailTool",
  "PlaceSmallFireStationTool", "PlaceLargeFireStationTool", "PlaceClinicTool", "PlaceHospitalTool",
  "PlaceElementarySchoolTool", "PlaceHighSchoolTool", "PlaceCollegeTool", "PlaceFerryTerminalTool",
  "PlaceLotTool", "SignTool", "LabelTool",
}

-- PlaceLotTool (0xec3e82f8) reads parameter 0 with AsUint32 and invokes that catalog item only when
-- it is not 0 (cSC4View3DWin::ProcessCommand 0x10078e2e0). Without an argument nothing starts, and a
-- Lua number arrives as a float64 variant, so no argument from a script names a lot: no input control
-- is the expected result.
local NO_CONTROL = { PlaceLotTool = true }

local function run_case(c)
  must(c.tool)
  frames(5)
  if sc4test then
    local cls = port("tool")
    value("input_control", cls)
    if NO_CONTROL[c.tool] then
      expect_eq(cls, nil, "input control after " .. c.tool)
    else
      expect(cls ~= nil, "no input control after " .. c.tool)
    end
  end
  must("Cancel")
  frames(2)
  if sc4test then expect_eq(port("tool"), nil, "input control after Cancel") end
end

local cases = {}
local i = 1
while TOOLS[i] do
  table.insert(cases, { name = TOOLS[i], tool = TOOLS[i], run = run_case })
  i = i + 1
end

main(function()
  run_family("tools", cases, { reset = "once" })
end)
