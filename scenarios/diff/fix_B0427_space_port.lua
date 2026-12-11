-- scenarios/diff/fix_B0427_space_port.lua: the Space Port reward's demand effects (community fix
-- B0427, setting b0427_space_port_cap_relief).
-- The Space Port's description promises a boost for high-tech industry, but its building exemplar
-- carries no cap relief at all, so in the original the I-HT Cap demand (0x4c00) gets nothing from
-- it. The community fix adds 150000 of I-HT cap relief for that exemplar (what the shipped
-- Advanced Research Center gives). With fixes off the port must write the original's demand rows;
-- with the fix on, the 0x4c00 supply is 150000 higher once the Space Port stands.
--   space_port: an empty new town, the Space Port (lot RW5x4_launchpad, 7x6 cells) placed in the
--     middle, then one month (the clean first case).
--   baseline: the same empty town with no lot (what the space_port rows are read against).
-- Recorded: the placement status and building count, and every demand row (supply, demand) that
-- is not all zero, plus the I-HT Cap row always, right after the placement and after one month.
-- Checked: both cases against the original's recording (original_gate; the recordings are the fixes-off behaviour), and
-- in every setting: the I-HT Cap row is in the dump at each read, the Space Port goes in (status 0, one building
-- on its footprint) and never lowers the I-HT Cap supply, while the empty baseline town leaves that supply untouched
-- through the month.
-- Run: tools/sc4diff.py scenarios/diff/fix_B0427_space_port.lua
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "fix_B0427.space_port", "fix_B0427.baseline" })

-- The Space Port lot configuration (SimCity_1.dat, 7x6 cells).
local SPACE_PORT = { id = tonumber("4bb1058d", 16), w = 7, d = 6 }
local IHT_CAP = "00004c00"

-- Every demand row of the dump that is not all zero, and the I-HT Cap row always. Returns the I-HT Cap supply as a
-- number (nil when the dump or its row is missing: a failed check on the port).
local function demand_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".rows", "no dump")
    return nil
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".rows", "dump unreadable")
    return nil
  end
  local cap = nil
  for line in f:lines() do
    local _, _, k, s, d = string.find(line, "^demand (%x+) supply=(%S+) demand=(%S+)")
    if k and (k == IHT_CAP or s ~= "0" or d ~= "0") then
      value(tag .. ".demand." .. k, s .. " " .. d)
    end
    if k == IHT_CAP then cap = tonumber(s) end
  end
  f:close()
  if sc4test then expect(cap ~= nil, tag .. ": the dump has no I-HT Cap demand row") end
  return cap
end

local function place_space_port(x, z)
  local st = call("PlaceLot", SPACE_PORT.id, x + math.floor(SPACE_PORT.w / 2), z + math.floor(SPACE_PORT.d / 2), 0, false, false)
  value("space_port.place", tostring(st) .. " " .. x .. "," .. z)
  frames(2)
  local n = count("Building", x, z, x + SPACE_PORT.w - 1, z + SPACE_PORT.d - 1)
  value("space_port.buildings", n)
  expect_eq(st, 0, "PlaceLot of the Space Port")
  expect_eq(n, 1, "buildings on the Space Port's footprint")
end

main(function()
  local region = argval("region", "Timbuktu")

  case("fix_B0427.space_port", function()
    if not play_new_city(region, "small") then return end
    guard()
    local before = demand_rows("m00.before")
    place_space_port(28, 28)
    frames(10)
    local after = demand_rows("m00.after")
    advance_month()
    local month = demand_rows("m01")
    if before and after and month then
      expect(after >= before, "the Space Port lowered the I-HT Cap supply: " .. before .. " -> " .. after)
      expect(month >= before, "the I-HT Cap supply is lower after the month than before the Space Port: " .. month)
    end
  end)

  case("fix_B0427.baseline", function()
    if not play_new_city(region, "small") then return end
    guard()
    local before = demand_rows("m00.before")
    frames(12)
    local after = demand_rows("m00.after")
    advance_month()
    local month = demand_rows("m01")
    if before and after and month then
      expect_eq(after, before, "the I-HT Cap supply moved in an empty town")
      expect_eq(month, before, "the I-HT Cap supply moved over the month in an empty town")
    end
  end)
end)
