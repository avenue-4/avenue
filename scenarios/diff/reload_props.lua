-- scenarios/diff/reload_props.lua: the props and the water service of a city saved, quit and
-- loaded again, then 5 paused frames, as the port's sc4test.save_reload_same (crates/sc4test
-- lua.rs) does (B0334).
--
-- Why: with the wgpu driver the port's month-12 savecheck of the mayor robot's new_2m run found
-- 6 more prop occupants (0xa823821e, on low-density residential lots) and `sim plumbing
-- watered` 325 -> 0 after the reload; on the null driver the same check passes. The 3D view
-- paints only with a real driver, and cSC4View3DWin's paint drives the animation ticks, so the
-- original (which always paints) answers whether the reload itself adds those props.
--
-- The robot's 118 decisions of its failing run up to month 12 (soak run of mayor.new_2m on
-- master a870a6f6, SC4TEST_GPU=1, made fixed by tools/sc4mayor2script.py --months 12), then: dump "before"; SaveCity; QuitCity; LoadCity of the same name with no settle
-- frames; SimSpeedPause; 5 frames; dump "after"; then 5 more paused frames and 10 unpaused ones,
-- dumped as "later" and "running". Values: occupant counts by type and the plumbing fields of
-- each dump.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local N = 0
--- One command, its status as a value (the comparison reads it).
function act(name, ...)
  N = N + 1
  local st = call(name, unpack(arg))
  value("a." .. N .. "." .. name, tostring(st))
  return st
end

function lot(name, x1, z1, facing)
  local l = lot_named(name)
  if not expect(l ~= nil, "no catalog lot " .. name) then return end
  local w, d = l.w, l.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  N = N + 1
  local st = call("PlaceLot", l.id, x1 + math.floor(w / 2), z1 + math.floor(d / 2), facing, false, false)
  value("a." .. N .. ".PlaceLot", tostring(st))
end

function funding(f)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local fh = io.open(path, "r")
  if not fh then return end
  local ids = {}
  for line in fh:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then table.insert(ids, tonumber(k, 16)) end
  end
  fh:close()
  step_funding(ids, f, "funding")
end

-- The advisor popup (window 0x4a9db60c) closed by its "Close" button, as mayor.lua does.
local function close_modals()
  if not (sc4test and sc4test.ui_find and sc4test.click) then return end
  local k = 0
  while k < 6 and sc4test.ui_find("0x4a9db60c") do
    if not sc4test.click("0x4a9db60c/0x00000005/0x00000001") and sc4test.key then sc4test.key("esc") end
    frames(3)
    k = k + 1
  end
end

-- The robot's mayor_reenter (scenarios/lua/mayor.lua): the load as play_open_city does it, popups
-- on for the settle frames (the simulators' enable 0x6ac284f3 waits for the terrain's 0xca63d517).
function reenter(name)
  -- The city this replay founded (the robot's own run may have named its city otherwise).
  local _, cur = call("GetCityName")
  if type(cur) == "string" and cur ~= "" then name = cur end
  call("SaveCity")
  frames(10)
  if not leave_city() then return end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  local i = 0
  while i < settle do
    frames(1)
    close_modals()
    i = i + 1
  end
  call("SetPopupModalDialogsEnabled", false)
  frames(2)
  close_modals()
  call("SimSpeedPause")
  frames(5)
end

-- { month, function } in the robot's order.
local PLAN = {
  { 0, function() act("PlaceNetwork", "Road", 6, 39, 63, 39, false) end }, -- [edge: the road only, its neighbour connection is not replayed] outside first: no neighbour connection yet; the trunk leaves the town by the east edge at (63,39), a region tile lies across; dragged 58 cells onto the border going out so the network tool offers the connection (AttemptNeighborConnections 0x10018bdc6), try 1
  { 0, function() lot("Up4x4_CoalPowerPlant", 56, 40, 0) end }, -- power: no plant yet; Up4x4_CoalPowerPlant at (56,40) utility slot 1 across the trunk from the industry, frontage on the connected road at (56,39) facing north
  { 0, function() act("PlaceNetwork", "Street", 30, 39, 30, 50, false) end }, -- streets first: a Street of block 7 of R1 (30,39)-(30,50), from the road it hangs on
  { 0, function() act("PlaceNetwork", "Street", 23, 39, 23, 50, false) end }, -- streets first: a Street of block 7 of R1 (23,39)-(23,50), from the road it hangs on
  { 0, function() act("PlaceZone", 1, 24, 40, 29, 49) end }, -- start: homes first, 0 of the canon's 180 cells (demand R 20 C 14 I 100); next block of R1 (6x10 at (24,40), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Street", 30, 50, 9, 50, false) end }, -- R1: loop road across the far ends of its streets (30,50)-(9,50), a second way out
  { 0, function() act("PlaceNetwork", "Street", 16, 39, 16, 50, false) end }, -- streets first: a Street of block 8 of R1 (16,39)-(16,50), from the road it hangs on
  { 0, function() act("PlaceZone", 1, 17, 40, 22, 49) end }, -- start: homes first, 0 of the canon's 180 cells (demand R 20 C 14 I 100); next block of R1 (6x10 at (17,40), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Street", 9, 39, 9, 50, false) end }, -- streets first: a Street of block 9 of R1 (9,39)-(9,50), from the road it hangs on
  { 0, function() act("PlaceZone", 1, 10, 40, 15, 49) end }, -- start: homes first, 0 of the canon's 180 cells (demand R 20 C 14 I 100); next block of R1 (6x10 at (10,40), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Road", 60, 39, 60, 28, false) end }, -- streets first: a Road of block 0 of I1 (60,39)-(60,28), from the road it hangs on
  { 0, function() act("PlaceNetwork", "Road", 57, 39, 57, 28, false) end }, -- streets first: a Road of block 0 of I1 (57,39)-(57,28), from the road it hangs on
  { 0, function() act("PlaceZone", 8, 58, 29, 59, 38) end }, -- start: jobs for the first homes, 0 of the canon's 120 cells (demand R 20 C 14 I 100); next block of I1 (2x10 at (58,29), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Road", 60, 28, 45, 28, false) end }, -- I1: loop road across the far ends of its streets (60,28)-(45,28), a second way out
  { 0, function() act("PlaceNetwork", "Road", 54, 39, 54, 28, false) end }, -- streets first: a Road of block 1 of I1 (54,39)-(54,28), from the road it hangs on
  { 0, function() act("PlaceZone", 8, 55, 29, 56, 38) end }, -- start: jobs for the first homes, 0 of the canon's 120 cells (demand R 20 C 14 I 100); next block of I1 (2x10 at (55,29), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Road", 51, 39, 51, 28, false) end }, -- streets first: a Road of block 2 of I1 (51,39)-(51,28), from the road it hangs on
  { 0, function() act("PlaceZone", 8, 52, 29, 53, 38) end }, -- start: jobs for the first homes, 0 of the canon's 120 cells (demand R 20 C 14 I 100); next block of I1 (2x10 at (52,29), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Road", 48, 39, 48, 28, false) end }, -- streets first: a Road of block 3 of I1 (48,39)-(48,28), from the road it hangs on
  { 0, function() act("PlaceZone", 8, 49, 29, 50, 38) end }, -- start: jobs for the first homes, 0 of the canon's 120 cells (demand R 20 C 14 I 100); next block of I1 (2x10 at (49,29), between 3 roads, every lot row facing one)
  { 0, function() act("PlaceNetwork", "Road", 45, 39, 45, 28, false) end }, -- streets first: a Road of block 4 of I1 (45,39)-(45,28), from the road it hangs on
  { 0, function() act("PlaceZone", 8, 46, 29, 47, 38) end }, -- start: jobs for the first homes, 0 of the canon's 120 cells (demand R 20 C 14 I 100); next block of I1 (2x10 at (46,29), between 3 roads, every lot row facing one)
  { 0, function() step_taxes({ all = 8.5 }, "tax") end }, -- money: taxes by demand: R 20 wants 8% (lower taxes raise the demands' tax modifier, UpdateTaxAndEconomyModifiers 0x10022718a); funds 500000, income 0, expense 0: a surplus
  { 1, function() act("PlaceNetwork", "PowerLine", 44, 40, 44, 45, false) end }, -- power: 150 zoned cells around (31,45) are out of every plant's wires (neighbourhood 2, UpdateWireBits 0x100212eb4); line of 19 cells from the plant's grid, run (44,40)-(44,45)
  { 1, function() act("PlaceNetwork", "PowerLine", 44, 45, 31, 45, false) end }, -- power: 150 zoned cells around (31,45) are out of every plant's wires (neighbourhood 2, UpdateWireBits 0x100212eb4); line of 19 cells from the plant's grid, run (44,45)-(31,45)
  { 1, function() act("PlaceNetwork", "Street", 30, 39, 30, 28, false) end }, -- streets first: a Street of block 10 of R2 (30,39)-(30,28), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Street", 23, 39, 23, 28, false) end }, -- streets first: a Street of block 10 of R2 (23,39)-(23,28), from the road it hangs on
  { 1, function() act("PlaceZone", 1, 24, 29, 29, 38) end }, -- start: homes first, 150 of the canon's 180 cells (demand R 459 C 15 I -56); next block of R2 (6x10 at (24,29), between 3 roads, every lot row facing one)
  { 1, function() act("PlaceNetwork", "Street", 30, 28, 9, 28, false) end }, -- R2: loop road across the far ends of its streets (30,28)-(9,28), a second way out
  { 1, function() act("PlaceNetwork", "Road", 43, 39, 43, 35, false) end }, -- streets first: a Road of block 5 of C1 (43,39)-(43,35), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Road", 43, 35, 32, 35, false) end }, -- streets first: a Road of block 5 of C1 (43,35)-(32,35), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Road", 32, 39, 32, 35, false) end }, -- streets first: a Road of block 5 of C1 (32,39)-(32,35), from the road it hangs on
  { 1, function() act("PlaceZone", 4, 33, 36, 42, 38) end }, -- start: shops along the trunk for the first homes, 0 of the canon's 60 cells (demand R 459 C 15 I -56); next block of C1 (10x3 at (33,36), between 4 roads, every lot row facing one)
  { 1, function() act("PlaceNetwork", "Road", 43, 39, 43, 43, false) end }, -- streets first: a Road of block 6 of C2 (43,39)-(43,43), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Road", 43, 43, 32, 43, false) end }, -- streets first: a Road of block 6 of C2 (43,43)-(32,43), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Road", 32, 39, 32, 43, false) end }, -- streets first: a Road of block 6 of C2 (32,39)-(32,43), from the road it hangs on
  { 1, function() act("PlaceZone", 4, 33, 40, 42, 42) end }, -- start: shops along the trunk for the first homes, 0 of the canon's 60 cells (demand R 459 C 15 I -56); next block of C2 (10x3 at (33,40), between 4 roads, every lot row facing one)
  { 1, function() act("PlaceNetwork", "Road", 60, 28, 60, 17, false) end }, -- streets first: a Road of block 13 of I2 (60,28)-(60,17), from the road it hangs on
  { 1, function() act("PlaceNetwork", "Road", 57, 28, 57, 17, false) end }, -- streets first: a Road of block 13 of I2 (57,28)-(57,17), from the road it hangs on
  { 1, function() act("PlaceZone", 8, 58, 18, 59, 27) end }, -- start: jobs for the first homes, 90 of the canon's 120 cells (demand R 459 C 15 I -56); next block of I2 (2x10 at (58,18), between 3 roads, every lot row facing one)
  { 1, function() act("PlaceNetwork", "Road", 60, 17, 45, 17, false) end }, -- I2: loop road across the far ends of its streets (60,17)-(45,17), a second way out
  { 1, function() lot("CV1x2_2engineStationHouse", 50, 40, 0) end }, -- services: I1 has 14 buildings, fire coverage 0.0 < 8; CV1x2_2engineStationHouse at (50,40) 9 cells from its centre, frontage facing north
  { 2, function() act("PlaceNetwork", "Road", 17, 50, 17, 54, false) end }, -- streets first: a Road of block 18 of C3 (17,50)-(17,54), from the road it hangs on
  { 2, function() act("PlaceNetwork", "Road", 17, 54, 30, 54, false) end }, -- streets first: a Road of block 18 of C3 (17,54)-(30,54), from the road it hangs on
  { 2, function() act("PlaceNetwork", "Road", 30, 50, 30, 54, false) end }, -- streets first: a Road of block 18 of C3 (30,50)-(30,54), from the road it hangs on
  { 2, function() act("PlaceZone", 4, 18, 51, 29, 53) end }, -- start: shops along the trunk for the first homes, 54 of the canon's 60 cells (demand R 158 C -11 I 103); next block of C3 (12x3 at (18,51), between 4 roads, every lot row facing one)
  { 2, function() act("PlaceNetwork", "Road", 54, 28, 54, 17, false) end }, -- streets first: a Road of block 14 of I2 (54,28)-(54,17), from the road it hangs on
  { 2, function() act("PlaceZone", 8, 55, 18, 56, 27) end }, -- start: jobs for the first homes, 108 of the canon's 120 cells (demand R 158 C -11 I 103); next block of I2 (2x10 at (55,18), between 3 roads, every lot row facing one)
  { 2, function() lot("CV1x2_2engineStationHouse", 18, 26, 2) end }, -- services: R2 has 18 buildings, fire coverage 6.7 < 8; CV1x2_2engineStationHouse at (18,26) 8 cells from its centre, frontage facing south
  { 2, function() lot("PZ1x1_ParkFlowerGarden1", 16, 51, 1) end }, -- parks: R1 has 56 built lots and 0 park(s) near; PZ1x1_ParkFlowerGarden1 at (16,51) 10 cells from its centre, frontage facing east
  { 2, function() reenter("Playville") end }, -- explore: exit to the region and come back
  { 3, function() act("PlaceNetwork", "PowerLine", 22, 27, 20, 27, false) end }, -- power: 2 zoned cells around (20,27) are out of every plant's wires (neighbourhood 2, UpdateWireBits 0x100212eb4); line of 3 cells from the plant's grid, run (22,27)-(20,27)
  { 3, function() lot("Uw1x1_WaterPumpingStation", 8, 44, 1) end }, -- water: 0 people, month 3, no water capacity; Uw1x1_WaterPumpingStation at (8,44) 11 cells from the homes, 20+ from industry and plants, frontage facing east
  { 3, function() act("PlaceNetwork", "Pipe", 8, 44, 9, 44, false) end }, -- water: the pump's pipe to the road at (9,44)
  { 3, function() act("PlaceNetwork", "Pipe", 63, 39, 6, 39, false) end }, -- water: pipe under the road (63,39)-(6,39)
  { 3, function() act("PlaceNetwork", "Pipe", 60, 39, 60, 28, false) end }, -- water: pipe under the road (60,39)-(60,28)
  { 3, function() act("PlaceNetwork", "Pipe", 57, 39, 57, 28, false) end }, -- water: pipe under the road (57,39)-(57,28)
  { 3, function() act("PlaceNetwork", "Pipe", 54, 39, 54, 28, false) end }, -- water: pipe under the road (54,39)-(54,28)
  { 3, function() act("PlaceNetwork", "Street", 16, 39, 16, 28, false) end }, -- streets first: a Street of block 11 of R2 (16,39)-(16,28), from the road it hangs on
  { 3, function() act("PlaceZone", 1, 17, 29, 22, 38) end }, -- demand R 587 C -38 I -1: R 587 over its threshold 100, 17 of 195 zoned cells waiting; next block of R2 (6x10 at (17,29), between 3 roads, every lot row facing one)
  { 4, function() act("PlaceNetwork", "Pipe", 51, 39, 51, 28, false) end }, -- water: pipe under the road (51,39)-(51,28)
  { 4, function() act("PlaceNetwork", "Pipe", 48, 39, 48, 28, false) end }, -- water: pipe under the road (48,39)-(48,28)
  { 4, function() act("PlaceNetwork", "Pipe", 45, 39, 45, 28, false) end }, -- water: pipe under the road (45,39)-(45,28)
  { 4, function() act("PlaceNetwork", "Pipe", 43, 39, 43, 35, false) end }, -- water: pipe under the road (43,39)-(43,35)
  { 4, function() act("PlaceNetwork", "Street", 9, 39, 9, 28, false) end }, -- streets first: a Street of block 12 of R2 (9,39)-(9,28), from the road it hangs on
  { 4, function() act("PlaceZone", 1, 10, 29, 15, 38) end }, -- demand R 589 C -24 I -20: R 589 over its threshold 100, 30 of 240 zoned cells waiting; next block of R2 (6x10 at (10,29), between 3 roads, every lot row facing one)
  { 4, function() lot("CV3X2_4carLocalPrecinct", 42, 33, 2) end }, -- services: I1 has 24 buildings, police coverage 0.0 < 8; CV3X2_4carLocalPrecinct at (42,33) 9 cells from its centre, frontage facing south
  { 4, function() act("PlaceNetwork", "Rail", 37, 53, 42, 53, false) end }, -- explore: a short rail line in the strip
  { 5, function() act("PlaceNetwork", "Pipe", 43, 35, 32, 35, false) end }, -- water: pipe under the road (43,35)-(32,35)
  { 5, function() act("PlaceNetwork", "Pipe", 32, 39, 32, 35, false) end }, -- water: pipe under the road (32,39)-(32,35)
  { 5, function() act("PlaceNetwork", "Pipe", 43, 39, 43, 43, false) end }, -- water: pipe under the road (43,39)-(43,43)
  { 5, function() act("PlaceNetwork", "Pipe", 43, 43, 32, 43, false) end }, -- water: pipe under the road (43,43)-(32,43)
  { 5, function() act("PlaceNetwork", "Street", 30, 28, 30, 17, false) end }, -- streets first: a Street of block 19 of R3 (30,28)-(30,17), from the road it hangs on
  { 5, function() act("PlaceNetwork", "Street", 23, 28, 23, 17, false) end }, -- streets first: a Street of block 19 of R3 (23,28)-(23,17), from the road it hangs on
  { 5, function() act("PlaceZone", 1, 24, 18, 29, 27) end }, -- demand R 601 C 6 I 17: R 601 over its threshold 100, 38 of 285 zoned cells waiting; next block of R3 (6x10 at (24,18), between 3 roads, every lot row facing one)
  { 5, function() act("PlaceNetwork", "Street", 30, 17, 9, 17, false) end }, -- R3: loop road across the far ends of its streets (30,17)-(9,17), a second way out
  { 5, function() lot("CV1x2_2engineStationHouse", 15, 51, 0) end }, -- services: R1 has 86 buildings, fire coverage 0.0 < 8; CV1x2_2engineStationHouse at (15,51) 11 cells from its centre, frontage facing north
  { 5, function() step_taxes({ all = 9 }, "tax") end }, -- money: taxes by demand: R 601 wants 9% (lower taxes raise the demands' tax modifier, UpdateTaxAndEconomyModifiers 0x10022718a); funds 479185, income 448, expense 563: 4167 months of funds
  { 6, function() act("PlaceNetwork", "Pipe", 32, 39, 32, 43, false) end }, -- water: pipe under the road (32,39)-(32,43)
  { 6, function() act("PlaceNetwork", "Pipe", 30, 39, 30, 50, false) end }, -- water: pipe under the road (30,39)-(30,50)
  { 6, function() act("PlaceNetwork", "Pipe", 23, 39, 23, 50, false) end }, -- water: pipe under the road (23,39)-(23,50)
  { 6, function() act("PlaceNetwork", "Pipe", 16, 39, 16, 50, false) end }, -- water: pipe under the road (16,39)-(16,50)
  { 6, function() act("PlaceNetwork", "Street", 16, 28, 16, 17, false) end }, -- streets first: a Street of block 20 of R3 (16,28)-(16,17), from the road it hangs on
  { 6, function() act("PlaceZone", 1, 17, 18, 22, 27) end }, -- demand R 522 C -20 I -12: R 522 over its threshold 100, 15 of 333 zoned cells waiting; next block of R3 (6x10 at (17,18), between 3 roads, every lot row facing one)
  { 6, function() lot("CV1x2_UrgentCareClinic_0311", 31, 44, 3) end }, -- services: R1 has 86 buildings, no clinic within 14 cells; CV1x2_UrgentCareClinic_0311 at (31,44) 12 cells from its centre, frontage facing west
  { 6, function() lot("PZ1x1_Playground", 16, 52, 1) end }, -- parks: R1 has 86 built lots and 1 park(s) near; PZ1x1_Playground at (16,52) 11 cells from its centre, frontage facing east
  { 6, function() lot("Utils12x4_BusStation", 31, 38, 2) end }, -- explore: a bus stop by a connected road
  { 7, function() act("PlaceNetwork", "Pipe", 9, 39, 9, 50, false) end }, -- water: pipe under the road (9,39)-(9,50)
  { 7, function() act("PlaceNetwork", "Pipe", 30, 39, 30, 28, false) end }, -- water: pipe under the road (30,39)-(30,28)
  { 7, function() act("PlaceNetwork", "Pipe", 23, 39, 23, 28, false) end }, -- water: pipe under the road (23,39)-(23,28)
  { 7, function() act("PlaceNetwork", "Pipe", 16, 39, 16, 28, false) end }, -- water: pipe under the road (16,39)-(16,28)
  { 7, function() act("PlaceNetwork", "Street", 9, 28, 9, 17, false) end }, -- streets first: a Street of block 21 of R3 (9,28)-(9,17), from the road it hangs on
  { 7, function() act("PlaceZone", 1, 10, 18, 15, 27) end }, -- demand R 739 C -1 I -34: R 739 over its threshold 100, 55 of 387 zoned cells waiting; next block of R3 (6x10 at (10,18), between 3 roads, every lot row facing one)
  { 7, function() lot("CV3x3_K-8SmallSchool_0314", 14, 54, 1) end }, -- services: R1 has 86 buildings, no school within 14 cells; CV3x3_K-8SmallSchool_0314 at (14,54) 14 cells from its centre, frontage facing east
  { 8, function() act("PlaceZone", 0, 18, 25, 18, 25) end }, -- access: the game finds the zoned lot 1x1 at (18,25) without road access since month 7 (CalculateRoadAccess 0x100181c62): dezoned, it would never develop
  { 8, function() act("PlaceNetwork", "Pipe", 9, 39, 9, 28, false) end }, -- water: pipe under the road (9,39)-(9,28)
  { 8, function() act("PlaceNetwork", "Pipe", 60, 28, 60, 17, false) end }, -- water: pipe under the road (60,28)-(60,17)
  { 8, function() act("PlaceNetwork", "Pipe", 57, 28, 57, 17, false) end }, -- water: pipe under the road (57,28)-(57,17)
  { 8, function() act("PlaceNetwork", "Pipe", 54, 28, 54, 17, false) end }, -- water: pipe under the road (54,28)-(54,17)
  { 8, function() act("PlaceZone", 2, 24, 40, 29, 49) end }, -- demand R 711 C -2 I -2: R 711 over its threshold 100, 18 of 440 zoned cells waiting; no R block left: the block at (24,40) 6x10 is mostly built, upzoned to zone 2 (the city has water 1238/19999)
  { 8, function() lot("CV3x3_K-8SmallSchool_0314", 6, 33, 1) end }, -- services: R2 has 76 buildings, no school within 14 cells; CV3x3_K-8SmallSchool_0314 at (6,33) 12 cells from its centre, frontage facing east
  { 8, function() port("bond", 15000) end }, -- explore: take a bond
  { 9, function() act("PlaceNetwork", "Pipe", 17, 50, 17, 54, false) end }, -- water: pipe under the road (17,50)-(17,54)
  { 9, function() act("PlaceNetwork", "Pipe", 17, 54, 30, 54, false) end }, -- water: pipe under the road (17,54)-(30,54)
  { 9, function() act("PlaceNetwork", "Pipe", 30, 50, 30, 54, false) end }, -- water: pipe under the road (30,50)-(30,54)
  { 9, function() act("PlaceNetwork", "Pipe", 30, 28, 30, 17, false) end }, -- water: pipe under the road (30,28)-(30,17)
  { 9, function() lot("CV1x2_2engineStationHouse", 52, 15, 2) end }, -- services: I2 has 9 buildings, fire coverage 0.0 < 8; CV1x2_2engineStationHouse at (52,15) 7 cells from its centre, frontage facing south
  { 10, function() act("PlaceNetwork", "Pipe", 23, 28, 23, 17, false) end }, -- water: pipe under the road (23,28)-(23,17)
  { 10, function() act("PlaceNetwork", "Pipe", 16, 28, 16, 17, false) end }, -- water: pipe under the road (16,28)-(16,17)
  { 10, function() act("PlaceNetwork", "Pipe", 9, 28, 9, 17, false) end }, -- water: pipe under the road (9,28)-(9,17)
  { 10, function() lot("CV3X2_4carLocalPrecinct", 31, 51, 3) end }, -- services: C3 has 5 buildings, police coverage 3.3 < 8; CV3X2_4carLocalPrecinct at (31,51) 8 cells from its centre, frontage facing west
  { 10, function() lot("PZ2x2_ParkGreens2", 13, 51, 0) end }, -- parks: R1 has 84 built lots and 2 park(s) near; PZ2x2_ParkGreens2 at (13,51) 13 cells from its centre, frontage facing north
  { 10, function() act("PlaceNetwork", "Road", 30, 39, 30, 28, false) end }, -- traffic: congestion 241 at (30,32) on a street; the street (30,39)-(30,28) becomes a road
  { 10, function() port("set_funding", 152604492, 0.8) end }, -- explore: one department to 80%
  { 11, function() act("PlaceZone", 2, 17, 40, 22, 49) end }, -- demand R 1262 C -79 I 14: R 1262 over its threshold 100, 0 of 440 zoned cells waiting; no R block left: the block at (17,40) 6x10 is mostly built, upzoned to zone 2 (the city has water 2001/19998)
  { 11, function() lot("CV1x2_UrgentCareClinic_0311", 7, 24, 1) end }, -- services: R3 has 71 buildings, no clinic within 14 cells; CV1x2_UrgentCareClinic_0311 at (7,24) 14 cells from its centre, frontage facing east
  { 12, function() act("PlaceNetwork", "Road", 16, 39, 16, 50, false) end }, -- traffic: congestion 192 at (16,50) on a street; the street (16,39)-(16,50) becomes a road
  -- m12 emoji tree 2 1 | explore: a tree emoji
  { 12, function() act("SetViewTarget", "cell", 5, 5) end }, -- explore: the camera on the emoji
  -- m12 savecheck | every 12 months
}

-- The occupant counts by type and the plumbing line of one dump, as values `<tag>.occ.<type>`,
-- `<tag>.plumbing`, `<tag>.power`.
local function props_dump(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag, "no dump")
    return
  end
  local fh = io.open(path, "r")
  if not fh then return end
  for line in fh:lines() do
    local _, _, t, n = string.find(line, "^occupants (%x+) (%d+)")
    if t then value(tag .. ".occ." .. t, n) end
    local _, _, tot = string.find(line, "^occupants total (%d+)")
    if tot then value(tag .. ".occ.total", tot) end
    if string.find(line, "^sim plumbing") then value(tag .. ".plumbing", line) end
    if string.find(line, "^sim power") then value(tag .. ".power", line) end
  end
  fh:close()
end

main(function()
  case("diff.reload_props", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    local last = argnum("months", 12)
    snapshot("m0")
    local i, month = 1, 0
    while true do
      while PLAN[i] and PLAN[i][1] == month do
        PLAN[i][2]()
        i = i + 1
      end
      if month >= last then break end
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. month)
        return
      end
      month = month + 1
      snapshot("m" .. month)
    end
    value("months", month)
    local _, name = call("GetCityName")
    name = name or "Playville"
    -- advance_month leaves the city paused (play.lua); SimSpeedPause toggles.
    props_dump("before")
    call("SaveCity")
    frames(10)
    if not leave_city() then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = enter_city(name, "any")
    SC4L.settle_frames = settle
    if not got then return end
    -- The takeover after LoadCity clears the pause the city's Read restored (both binaries).
    call("SimSpeedPause")
    frames(5)
    props_dump("after")
    frames(5)
    props_dump("later")
    call("SimSpeedPause")
    frames(10)
    call("SimSpeedPause")
    props_dump("running")
    leave_city()
  end)
end)
