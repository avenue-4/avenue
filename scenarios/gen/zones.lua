-- scenarios/gen/zones.lua: every zone type number PlaceZone takes x sizes. 16 numbers x 4 sizes
-- = 64 cases.
-- Command form (public command documentation, facts only: https://github.com/0xC0000054/sc4-game-command-documentation/blob/main/commands/Maxis/AppCommands.md):
--   PlaceZone <zone type number> <x1> <z1> <x2> <z2>, zone numbers 0..15 = None, residential
--   low/medium/high (1..3), commercial low/medium/high (4..6), Agriculture (7), Light Industrial
--   (8), Heavy Industrial (9), Military (10), Airport (11), Seaport (12), Spaceport (13),
--   Landfill (14), Plopped Building (15).
-- In the binary PlaceZone x1 z1 x2 z2 [more rects] [Sim] (0x10070711d) calls the zone manager's
-- PlaceZone with the region and the Sint32 zone number, and returns the cost in result 0.
-- 1..9 must succeed. 10..15 are not zones a player paints (OpenSC4 measured status 2 for 14 on the
-- Windows original): their status and cost are recorded, not required. 0 = dezone (a residential
-- zone is laid first, then zone 0 over it).
-- Each case: status, cost (and, paused, the funds delta: invariant 3), the zone at the centre
-- (port), then a dezone of the rectangle.
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")

local ZONES = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0 }
local MAY_FAIL = { [10] = true, [11] = true, [12] = true, [13] = true, [14] = true, [15] = true }

-- Inclusive rectangles inside a small (64x64) tile.
local SIZES = {
  { name = "1x1", r = { 20, 20, 20, 20 } },
  { name = "4x4", r = { 20, 20, 23, 23 } },
  { name = "16x16", r = { 10, 10, 25, 25 } },
  { name = "max", r = { 1, 1, 62, 62 } },
}

-- A big enough zone gets the zone tool's own streets, and for these the centre cell is one of
-- them: the original's run of this file (2026-11-18, scenarios/evidence/original-stage1/zones.16x16/
-- result.txt; B0296) reads `network` / `Street` at 17,17 for zones 2, 4, 5 and 6 on 10..25,
-- and the zone id for 1, 3, 7, 8 and 9.
local STREET_AT_CENTRE = {
  ["zone2.16x16"] = true, ["zone4.16x16"] = true, ["zone5.16x16"] = true, ["zone6.16x16"] = true,
}

local function run_case(c)
  local r = c.size.r
  if c.zone == 0 then must("PlaceZone", 1, r[1], r[2], r[3], r[4]) end
  local st, cost
  if MAY_FAIL[c.zone] then
    st, cost = call("PlaceZone", c.zone, r[1], r[2], r[3], r[4])
    value("status", st)
    value("cost", cost)
  else
    st, cost = costed("PlaceZone", c.zone, r[1], r[2], r[3], r[4])
  end
  frames(2)
  if sc4test and st == 0 then
    local cx, cz = math.floor((r[1] + r[3]) / 2), math.floor((r[2] + r[4]) / 2)
    local kind, detail = port("cell", cx, cz)
    if c.zone == 0 then
      expect(kind ~= "zone", "a zone is left at the centre after dezoning")
    elseif STREET_AT_CENTRE[c.name] then
      expect_eq(kind, "network", "cell at the centre (a street the zone tool laid)")
      expect_eq(detail, "Street", "network type at the centre")
    else
      expect_eq(kind, "zone", "cell at the centre")
      expect_eq(detail, c.zone, "zone id at the centre")
    end
  end
  if c.zone ~= 0 then call("PlaceZone", 0, r[1], r[2], r[3], r[4]) end
end

local cases = {}
local z = 1
while ZONES[z] do
  local s = 1
  while SIZES[s] do
    table.insert(cases, { name = "zone" .. ZONES[z] .. "." .. SIZES[s].name, zone = ZONES[z], size = SIZES[s], run = run_case })
    s = s + 1
  end
  z = z + 1
end

main(function()
  run_family("zones", cases)
end)
