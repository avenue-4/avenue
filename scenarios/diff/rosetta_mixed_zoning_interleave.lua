-- scenarios/diff/rosetta_mixed_zoning_interleave.lua: the same zoned area arranged in different orders along one
--   road, so land value, desirability and demand answer the neighbours of each block rather than its size.
--   interleaved_blocks: along the east side of the road, residential, commercial, residential, industry,
--     residential, commercial, residential blocks (17 rows of homes, 8 of shops, 4 of industry);
--   segregated_blocks: the same row counts in one block per class (homes, then shops, then industry);
--   direct_contact: homes and industry touching across one zone edge, no shops between them;
--   commercial_buffer: the same, with four rows of shops between the homes and the industry.
--   Each month records the snapshot (land value, the RCI demand, lots per class and state, the grids), the funds and
--   the buildings of every block, so the growth of each neighbourhood is compared, not only the totals.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_mixed_zoning_interleave.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The blocks of the current case: { { name, zone, z1, z2 }, ... } along x = 12..15.
local BLOCKS = {}

local LAYOUTS = {
  interleaved = { { "R1", 1, 16, 19 }, { "C1", 4, 20, 23 }, { "R2", 1, 24, 27 }, { "I1", 8, 28, 31 },
    { "R3", 1, 32, 35 }, { "C2", 4, 36, 39 }, { "R4", 1, 40, 44 } },
  segregated = { { "R", 1, 16, 32 }, { "C", 4, 33, 40 }, { "I", 8, 41, 44 } },
  direct = { { "R", 1, 16, 30 }, { "I", 8, 31, 44 } },
  buffer = { { "R", 1, 16, 26 }, { "C", 4, 27, 30 }, { "I", 8, 31, 44 } },
}

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i = 1
  while BLOCKS[i] do
    local b = BLOCKS[i]
    value(tag .. ".buildings." .. b[1], count("Building", 12, b[3], 15, b[4]))
    i = i + 1
  end
  if s then
    value(tag .. ".lots", lots_of(s, "R") .. " " .. lots_of(s, "C") .. " " .. lots_of(s, "I"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Coal plant, road x = 11 southwards from z = 16, the layout's blocks on its east side, pipe and tower.
local function town(layout)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  BLOCKS = LAYOUTS[layout]
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  local i = 1
  while BLOCKS[i] do
    local b = BLOCKS[i]
    step_zone(b[2], 12, b[3], 15, b[4], "zone." .. b[1])
    i = i + 1
  end
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

local function play(name, layout)
  case("rosetta_mixed_zoning_interleave." .. name, function()
    if not town(layout) then return end
    look("m0")
    if not run_months(1, 6) then return end
    expect(lots_of(PLAY.last, "R") > 0, "no residential lot after six months with power, water and a road")
    leave_city()
  end)
end

main(function()
  play("interleaved_blocks", "interleaved")
  play("segregated_blocks", "segregated")
  play("direct_contact", "direct")
  play("commercial_buffer", "buffer")
end)
