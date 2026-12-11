-- scenarios/diff/fix_B0426_opera_capacity.lua: the Opera House as a school in a city bigger than
-- its capacity (community fix B0426, setting b0426_opera_house_capacity; the private school of
-- B0560 has the same kind of capacity and is recorded here too).
-- The Opera House's building exemplar gives it a school capacity (0x8922041b) of only 1200 with a
-- city-wide coverage, and the simulator grades it like any school: once the city has more
-- students than that, its staff-to-students ratio drops below 1 and the grade it adds to every
-- tract it covers is diluted, so in the original a big city's education does not get what the
-- reward promises. The community fix reads that capacity as 25000 (the Opera House fix's value).
-- The private school (RW2x3_PrivateSchool_0318) ships with 1000 and has no fix yet (B0560).
-- With fixes off the port must write the original's values; with the fix on, the opera case's
-- education quotient must be higher than the original's from the first month the grade is
-- recomputed. London/Kensington is used because it has thousands of residents on both binaries.
--   opera: the Opera House on the first free 3x4 site beside a road (the clean first case).
--   private_school: the private school on the same site.
--   baseline: nothing placed (what the other two are read against).
-- Recorded: the site, the placement status, then the snapshot (population, EQ, ...) at m00 and
-- after each of 4 months.
-- Run: tools/sc4diff.py scenarios/diff/fix_B0426_opera_capacity.lua
-- Arguments: the prelude's, region:<name> (London), city:<name> (Kensington), months:<n> (4).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local LOTS = {
  opera = { id = tonumber("2a4946fb", 16) },
  private_school = { id = tonumber("01000002", 16) },
}
local SOLID = { "Building", "Network", "PowerPole", "PowerLine" }

-- The cells covered by any lot, from the dump's lot rows.
local function lot_cells()
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return nil end
  local f = io.open(path, "r")
  if not f then return nil end
  local cells = {}
  for line in f:lines() do
    local _, _, x, z, sx, sz = string.find(line, "^lot (%d+) (%d+) size=(%d+)x(%d+)")
    if x then
      local i = 0
      while i < tonumber(sx) do
        local j = 0
        while j < tonumber(sz) do
          cells[(tonumber(x) + i) .. "," .. (tonumber(z) + j)] = true
          j = j + 1
        end
        i = i + 1
      end
    end
  end
  f:close()
  return cells
end

local function box_free(cells, x, z)
  local i = -1
  while i <= 3 do
    local j = -1
    while j <= 4 do
      if cells[(x + i) .. "," .. (z + j)] then return false end
      j = j + 1
    end
    i = i + 1
  end
  return true
end

-- The first 3x4 box (scanning z, then x, in steps of 2) with no lot within one cell, nothing solid
-- inside and a network occupant in the ring around it.
local function next_site(cells, w, h, from)
  local k = 0
  local z = 2
  while z < h - 6 do
    local x = 2
    while x < w - 5 do
      if box_free(cells, x, z) and (count("Network", x - 1, z - 1, x + 3, z + 4) or 0) > 0
          and (count(SOLID, x, z, x + 2, z + 3) or 0) == 0 then
        k = k + 1
        if k > from then return x, z end
      end
      x = x + 2
    end
    z = z + 2
  end
  return nil
end

-- Finds the site and places `lot` there (false: nothing placed) with the first site and facing
-- that put a building down; up to 10 sites. The baseline records the same site.
local function prepare(lot)
  local cells = lot_cells()
  if not expect(cells ~= nil, "no dump") then return false end
  local w, h = city_size()
  -- Kensington has about 32000; the Opera House costs more, and PlaceLot answers 0 without placing
  -- a lot the city cannot pay for. Every case gets the same bond/deposit.
  guard(300000)
  local tries = 0
  while tries < 10 do
    local x, z = next_site(cells, w, h, tries)
    if not expect(x ~= nil, "no free 3x4 site beside a road") then return false end
    if not lot then
      -- The same frames as a placement at the first facing, so every case snapshots on the same days.
      frames(2)
      value("site", x .. "," .. z)
      return true
    end
    local facing = 0
    while facing < 4 do
      local st = call("PlaceLot", lot.id, x + 1, z + 2, facing, false, false)
      frames(2)
      local n = count("Building", x - 1, z - 1, x + 3, z + 4) or 0
      if st == 0 and n > 0 then
        value("site", x .. "," .. z)
        value("place", st .. " facing " .. facing .. " after " .. tries .. " sites")
        value("buildings", n)
        return true
      end
      facing = facing + 1
    end
    tries = tries + 1
  end
  return expect(false, "the lot was not placed on 10 sites")
end

local function play(name, lot)
  case("fix_B0426." .. name, function()
    if not play_open_city(argval("region", "London"), argval("city", "Kensington")) then return end
    PLAY.debt = false
    if not prepare(lot) then return end
    snapshot("m00")
    local n = argnum("months", 4)
    local m = 1
    while m <= n do
      if not advance_month() then return end
      local tag = "m0" .. m
      local s = snapshot(tag)
      if s then value(tag .. ".eq", s.eq or "none") end
      m = m + 1
    end
  end)
end

main(function()
  play("opera", LOTS.opera)
  play("private_school", LOTS.private_school)
  play("baseline", false)
end)
