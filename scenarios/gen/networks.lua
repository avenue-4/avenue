-- scenarios/gen/networks.lua: every network type number PlaceNetwork takes x a set of shapes.
-- Command form (public command documentation, facts only: https://github.com/0xC0000054/sc4-game-command-documentation/blob/main/commands/Maxis/AppCommands.md):
--   PlaceNetwork <network type number> <x1> <z1> <x2> <z2>, type numbers 0..12 =
--   Road, Rail, Highway, Street, Water Pipe, Power Pole, Avenue, Subway, Light Rail, Monorail,
--   One Way Road, Dirt Road, Ground Highway.
-- In the binary (cGZToolCommandSystemSupport::DoMessage 0x100707c7c) the names Road, Rail,
-- Highway, Street, Pipe, PowerLine, Avenue, Subway, LightRail map to 0..8, any other value is read
-- as a number (signed, <= 12 passes: `cmpl $0xc; jg` at 0x100707dd4), and parameter 5 (the drag
-- flag) is read too; a missing parameter is the set's default variant (operator[] 0x1003db146).
-- The cases use the documented form: the number, five parameters. 13 types x 7 shapes = 91 cases.
-- Each case: status 0, network occupants in the box afterwards, then Demolish of the box and
-- (invariant 5) none left on the surface. Values: occupants placed / left per case.
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")

-- The type numbers 0..12; the case labels keep the binary's own names for 0..8 (port_skips.txt
-- and the original's results use them) and the documented names for 9..12.
local NETWORK_NAMES = {
  [0] = "Road", [1] = "Rail", [2] = "Highway", [3] = "Street", [4] = "Pipe", [5] = "PowerLine",
  [6] = "Avenue", [7] = "Subway", [8] = "LightRail", [9] = "Monorail", [10] = "OneWayRoad",
  [11] = "DirtRoad", [12] = "GroundHighway",
}
local ROAD = 0

-- Shapes inside a small (64x64) tile. Each is a list of {x1, z1, x2, z2} calls; `cross` lays a
-- road first and crosses it.
local SHAPES = {
  { name = "straight_x", segs = { { 8, 20, 40, 20 } } },
  { name = "straight_z", segs = { { 20, 8, 20, 40 } } },
  { name = "diagonal", segs = { { 8, 8, 30, 30 } } },
  { name = "L", segs = { { 8, 30, 30, 30 }, { 30, 30, 30, 50 } } },
  { name = "short", segs = { { 20, 20, 21, 20 } } },
  { name = "long", segs = { { 2, 32, 61, 32 } } },
  { name = "cross", first = { ROAD, 8, 25, 40, 25 }, segs = { { 24, 10, 24, 40 } } },
}

-- What GetOccupantCount should find for a network: the network occupants plus, for power lines,
-- the poles and wires (cSC4StringSpecificationOccupantFilter type names).
local function kinds_of(net)
  if net == 5 then return { "Network", "PowerPole", "PowerLine" } end
  return { "Network" }
end

-- Pipes and subways are underground: Demolish may leave them (only measured, not required).
local UNDERGROUND = { [4] = true, [7] = true }

-- Segments the original refuses with status 2 (B0294), by case name: the original's own run of
-- this file (2026-11-18, scenarios/evidence/original-stage1/networks.*/result.txt) answered 2 for the
-- second segment of Highway.L, Avenue.L, LightRail.L, Monorail.L and GroundHighway.L (the turn
-- at 30,30), and for the only segment of Avenue.short (a two-cell avenue) and DirtRoad.cross (a
-- dirt road across a road). A refused segment places nothing: a case whose every segment is
-- refused has no occupant in the box and an empty start cell, in the original too.
local REFUSED = {
  ["Highway.L"] = { [2] = true }, ["Avenue.L"] = { [2] = true }, ["LightRail.L"] = { [2] = true },
  ["Monorail.L"] = { [2] = true }, ["GroundHighway.L"] = { [2] = true },
  ["Avenue.short"] = { [1] = true }, ["DirtRoad.cross"] = { [1] = true },
}

-- What sc4test.cell reads at the first segment's start. A power line's start cell holds its pole,
-- an occupant without network bits in the cell walk, so the probe says "building" there in the
-- original (B0295: all 7 PowerLine cases, scenarios/evidence/original-stage1/networks.PowerLine/
-- result.txt; play/kensington.lua powerline, .tasks/diff/play_kensington/original/
-- kensington.powerline/steps.txt step 7 `sc4test.cell 30 40 -> "building" 1`).
local function start_cell_kind(net)
  if net == 5 then return "building" end
  return "network"
end

local function run_case(c)
  local x1, z1, x2, z2 = bbox(c.shape.segs, 1)
  if c.shape.first then
    local f = c.shape.first
    must("PlaceNetwork", f[1], f[2], f[3], f[4], f[5])
  end
  local before = count(c.kinds, x1, z1, x2, z2) or 0
  local refused = REFUSED[c.name] or {}
  local any = false
  local i = 1
  while c.shape.segs[i] do
    local s = c.shape.segs[i]
    local st = call("PlaceNetwork", c.net, s[1], s[2], s[3], s[4])
    value("status" .. i, st)
    local want = 0
    if refused[i] then want = 2 else any = true end
    expect_eq(st, want, "PlaceNetwork " .. c.net .. " (" .. NETWORK_NAMES[c.net] .. ") segment " .. i)
    i = i + 1
  end
  frames(2)
  local placed = (count(c.kinds, x1, z1, x2, z2) or 0) - before
  value("placed", placed)
  if any then
    expect(placed > 0, "no network occupant in the box")
  else
    expect_eq(placed, 0, "occupants placed by refused segments")
  end
  if sc4test then
    local s = c.shape.segs[1]
    local want = start_cell_kind(c.net)
    if refused[1] then want = "empty" end
    expect_eq(port("cell", s[1], s[2]), want, "cell at the first segment's start")
  end

  -- Demolish x1 z1 x2 z2 None (0x1007074de): result 0 is the cost, which the command does not charge (B0018).
  uncharged("Demolish", x1, z1, x2, z2, "None")
  frames(2)
  local left = count(c.kinds, x1, z1, x2, z2)
  value("left", left)
  if not UNDERGROUND[c.net] then expect_eq(left, 0, "occupants left after Demolish") end
end

local cases = {}
local net = 0
while NETWORK_NAMES[net] do
  local s = 1
  while SHAPES[s] do
    table.insert(cases, { name = NETWORK_NAMES[net] .. "." .. SHAPES[s].name, net = net, shape = SHAPES[s], kinds = kinds_of(net), run = run_case })
    s = s + 1
  end
  net = net + 1
end

main(function()
  run_family("networks", cases)
end)
