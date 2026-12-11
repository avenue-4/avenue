-- scenarios/regress/sat_12_pollution_air_water_industry.lua: dirty industry and a coal plant pollute the air and the
-- water of a piped town, and a water treatment plant cleans the water again.
--   industry_pollutes_then_treatment_cleans_water: a coal plant, a road, homes, dirty industry, a pipe and a water
--     tower; the town is watched for four months, a water treatment plant is joined to the pipe, and six more months
--     are watched. Checked on the pollution grids of every month's dump: before anything runs, air and water are as
--     clean as the garbage grid; in months 1 to 4 both the air and the water pollution differ from that clean grid;
--     the grid for the fourth kind of pollution never changes; from month 6 on the water pollution is the clean grid
--     again while the air pollution still differs from it;
--   bare_zones_do_not_pollute: a road and zones with no power and no industry building, three months: every pollution
--     grid is clean at the start (grids 0, 1 and 3 one clean hash, grid 2 the clean hash of its own size) and stays so.
-- Behaviour: the pollution simulator keeps one grid per kind of pollution, all zero in a town with nothing that
--   pollutes; a coal plant and dirty industry add air pollution and water pollution around them; the water treatment
--   plant removes the water pollution of the town's cells (the air pollution is not its business), and a grid that
--   holds only zeros is the same grid whatever built it.
-- Why: the town, the order of the steps and the hashes are those of diff/sim_d2_treatment.lua (case plant), which the
--   original game produced twice (evidence/original-snapshots/sim_d2_treatment.plant.txt: air and water pollution grids
--   equal to the garbage grid at month 0, both different from it in months 1 to 4; after the plant went in at the end of
--   month 4 the water grid is back to the clean hash from month 6 to month 10 while the air grid stays different, and
--   the garbage grid is the clean hash in all eleven snapshots). The pollution grids can only be read as hashes of
--   the whole grid, so "raises" is proved as "differs from the all-zero grid" (a pollution value is never negative).
--   The bare-zone case is the port's own control (the original has no recording of it).
-- Port only (the dump's pollution grid records are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_12
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Coal plant on 9..12 x 12..15, road x = 11 southwards, light industry x 7..10, residential x 12..15. The cell
-- (13, 15) touches the plant, so the water tower there is powered.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

-- A month and its snapshot; nil (and a failure) when the date did not move.
local function month(k)
  if not advance_month() then
    fail_at(1, "the date did not move in month " .. k)
    return nil
  end
  return snapshot(string.format("m%02d", k))
end

-- The hash of pollution grid 2 while it holds nothing: the original's value in every snapshot of
-- evidence/original-snapshots/sim_d2_treatment.plant.txt (grid 2 has its own size, so its clean hash is not that of
-- grids 0, 1 and 3).
local CLEAN_GRID2 = "b9d103fd6854a325"

-- The hash of the pollution grid `i` of a snapshot (nil when the dump has none).
local function grid(s, i)
  if not s then return nil end
  return s["grid_pollution" .. i]
end

main(function()
  case("regress.sat_12_pollution_air_water_industry.industry_pollutes_then_treatment_cleans_water", function()
    if not port_has("dump") then return skip("port only: the pollution grids are read from the state dump") end
    if not base_city() then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    local s0 = snapshot("m00")
    if not s0 then return end
    local clean = grid(s0, 3)
    expect(clean ~= nil, "the dump has no pollution grid 3")
    expect_eq(grid(s0, 0), clean, "air pollution grid at month 0 (a clean grid)")
    expect_eq(grid(s0, 1), clean, "water pollution grid at month 0 (a clean grid)")

    -- Four months of a coal plant and dirty industry beside the homes.
    local k = 1
    while k <= 4 do
      local s = month(k)
      if not s then return end
      expect(grid(s, 0) ~= clean, "month " .. k .. ": the air is as clean as an empty town's")
      expect(grid(s, 1) ~= clean, "month " .. k .. ": the water is as clean as an empty town's")
      expect_eq(grid(s, 3), clean, "month " .. k .. ": the grid of the fourth kind of pollution")
      k = k + 1
    end

    -- The water treatment plant, north of the tower, joined to the pipe.
    local f0 = play_funds()
    step_lot("treatment", 13, 8, 0, "treatment")
    step_net("Pipe", 13, 14, 13, 15, "pipe.treatment")
    local f1 = play_funds()
    expect(f0 ~= nil and f1 ~= nil and f1 < f0, "the water treatment plant cost nothing: funds " .. tostring(f0) .. " -> " .. tostring(f1))
    expect_eq(count("Building", 13, 8, 18, 14), 1, "buildings on the water treatment lot")
    snapshot("treated")

    -- Six more months: the water is cleaned from month 6 on, the air is not.
    k = 5
    while k <= 10 do
      local s = month(k)
      if not s then return end
      if k >= 6 then
        expect_eq(grid(s, 1), clean, "month " .. k .. ": water pollution after the treatment plant")
        expect(grid(s, 0) ~= clean, "month " .. k .. ": the air is clean although the coal plant and the industry still run")
      end
      expect_eq(grid(s, 3), clean, "month " .. k .. ": the grid of the fourth kind of pollution")
      k = k + 1
    end
    leave_city()
  end)

  case("regress.sat_12_pollution_air_water_industry.bare_zones_do_not_pollute", function()
    if not port_has("dump") then return skip("port only: the pollution grids are read from the state dump") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    local s0 = snapshot("m00")
    if not s0 then return end
    -- The clean hash of grids 0, 1 and 3 (one size), and of grid 2 (a grid of its own size, whose clean hash the
    -- original recorded in all eleven snapshots of sim_d2_treatment.plant).
    local clean = grid(s0, 3)
    expect(clean ~= nil, "the dump has no pollution grid 3")
    local want = { [0] = clean, [1] = clean, [2] = CLEAN_GRID2, [3] = clean }
    local i = 0
    while i <= 3 do
      expect_eq(grid(s0, i), want[i], "pollution grid " .. i .. " of the bare town at month 0")
      i = i + 1
    end
    local k = 1
    while k <= 3 do
      local s = month(k)
      if not s then return end
      -- Nothing is powered, so nothing grows: the zones stay bare and the grids stay clean.
      expect_eq(count("Building", 7, 16, 15, 44), 0, "month " .. k .. ": buildings on the unpowered zones")
      i = 0
      while i <= 3 do
        expect_eq(grid(s, i), want[i], "month " .. k .. ": pollution grid " .. i .. " of the bare town")
        i = i + 1
      end
      k = k + 1
    end
    leave_city()
  end)
end)
