-- scenarios/gen/city.lua: staged cities played for years, generated from one canonical
-- playthrough (scenarios/lua/play.lua has the steps, the snapshot and the plan runner).
-- sc4test: timeout 900
--
-- The canonical playthrough is the standard way the game is meant to be played: a small road
-- grid, low-density residential and industrial zones, a coal plant next to the industry with a
-- power line to the other blocks, water a few months later, commercial when its demand appears,
-- a road to the map edge for a neighbour connection, then services as the city grows (police,
-- fire, clinic, school, garbage, parks), a second neighbourhood, upzoning, and taxes kept sane.
-- Variants come from the same stage table by changing one value per axis; the case list is a
-- greedy pairwise cover of the axes (play.lua `pairwise`), the first case is the canonical one,
-- and each case is named by its axis values. Three deliberate bankruptcy cases follow (no budget
-- guard: zero taxes, overspending, underfunded departments).
--
-- Arguments: those of lua/family.lua (list, only:, from:, limit:), plus months:<n> (game months
-- per case; default 48 for the canonical case and the bankruptcies, 30 for the variants),
-- region:<name> (default Timbuktu), size:small|medium|large (default small: the layout needs
-- 64x64 cells), ox:<n> oz:<n> (the layout's origin, default 6 6), speed:slow|medium|fast,
-- month_frames:<n> (the frame cap per game month).
--
-- Layout (cells, origin ox, oz; small tile):
--   spine road x = ox, z oz..oz+28; five roads z = oz + 7k, x ox..ox+30; four blocks between them
--   blocks 0-1 (north): R in x ox+1..ox+18, C in x ox+19..ox+30; blocks 2-3: I
--   power line x = ox+31 along every block's east end; adjacent plant in block 2's east end;
--     the far plant (power by line) at ox+32.., oz+41.., the line running down to it
--   water: tower or pump at (ox-2, oz+2), pipe x = ox-1 and one pipe through each block's middle
--   civic strip z oz+29..oz+34 (between road oz+28 and the expansion road oz+35)
--   landfill east of the grid, x ox+33..ox+38, z oz+22..oz+27, reached by road oz+28
--   second neighbourhood (month 18): roads z = oz+35, oz+42, R between them

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")
use("play")

-- ----------------------------------------------------------------------------------------------
-- Axes. The first value of each is the canonical playthrough.
local AXES = {
  { "order", { "RI", "Rfirst", "Ifirst", "noR" } },          -- zones: R+I together / R then I / I then R / I+C, R at month 12
  { "power", { "coal_adj", "coal_line", "wind_adj", "gas_late" } }, -- next to I / far, by line / wind / gas at month 6
  { "water", { "tower", "pump", "none", "late" } },          -- month 3 / month 3 pump / never / month 24
  { "services", { "normal", "early", "none" } },             -- months 8..14 / month 1 / never
  { "density", { "low", "medium", "high" } },                -- zone densities; high adds avenue, rail and a station
  { "money", { "sane", "hightax", "ordinances" } },          -- tax guard / 12% everywhere / ordinances on at month 6
}

-- Tax indices of cISC4BudgetSimulator::SetTaxRate (0..11): R$ R$$ R$$$, Cs$ Cs$$ Cs$$$,
-- Co$$ Co$$$, IR ID IM IHT.
local TAX_ALL = 11

local function ordinance_id(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if string.find(string.lower(SC4ORDINANCES[i][1]), string.lower(name), 1, true) then
      return tonumber(SC4ORDINANCES[i][2], 16)
    end
    i = i + 1
  end
  return nil
end

-- The departments of the last snapshot's dump (`dept <key>` records): every one of them.
local function all_departments()
  local ids = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids end
  local f = io.open(path, "r")
  if not f then return ids end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then table.insert(ids, tonumber(k, 16)) end
  end
  f:close()
  return ids
end

-- ----------------------------------------------------------------------------------------------
-- The plan of one variant `v` ({ order = ..., power = ..., ... }; v.debt etc. for the bankruptcy
-- cases).

local function build_plan(v)
  local ox, oz = argnum("ox", 6), argnum("oz", 6)
  local W = 30
  local function bz1(k) return oz + 1 + 7 * k end
  local function bz2(k) return oz + 6 + 7 * k end
  local dens = { low = { 1, 4, 8 }, medium = { 2, 5, 8 }, high = { 3, 6, 9 } }
  local R, C, I = dens[v.density][1], dens[v.density][2], dens[v.density][3]
  local adj_plant = v.power == "coal_adj" or v.power == "wind_adj" or v.power == "gas_late"
  -- broke_overspend lays the college on 44,7 and the hospital on 28,35 in month 1, the sites the
  -- month-30 treatment plant and hospital use: the original refuses both with status 2 (its own
  -- run of this file, 2026-11-18, scenarios/evidence/original-stage1/city.broke_overspend/result.txt
  -- `s.water_treatment.treatment 2`, `s.hospital_library.hospital 2`; B0292).
  local taken = 0
  if v.broke == "overspend" then taken = 2 end
  local stages = {}
  local function stage(name, at, run, opts)
    local st = { name = name, at = at, run = run }
    if opts then for k, x in pairs(opts) do st[k] = x end end
    table.insert(stages, st)
  end

  -- Month 0: the road grid.
  stage("roads", 0, function()
    step_net("Road", ox, oz, ox, oz + 28, "spine")
    local k = 0
    while k <= 4 do
      step_net("Road", ox, oz + 7 * k, ox + W, oz + 7 * k, "road" .. k)
      k = k + 1
    end
  end)

  -- Zones, in the order of the axis.
  local function zone_R()
    step_zone(R, ox + 1, bz1(0), ox + 18, bz2(0), "R0")
    step_zone(R, ox + 1, bz1(1), ox + 18, bz2(1), "R1")
  end
  local function zone_I()
    if adj_plant then
      step_zone(I, ox + 1, bz1(2), ox + W - 4, bz2(2), "I2")
      step_zone(I, ox + W - 3, bz1(2) + 4, ox + W, bz2(2), "I2e")
    else
      step_zone(I, ox + 1, bz1(2), ox + W, bz2(2), "I2")
    end
    step_zone(I, ox + 1, bz1(3), ox + W, bz2(3), "I3")
  end
  local function zone_C()
    step_zone(C, ox + 19, bz1(0), ox + W, bz2(0), "C0")
    step_zone(C, ox + 19, bz1(1), ox + W, bz2(1), "C1")
  end
  if v.order == "RI" then
    stage("zone_R", 0, zone_R)
    stage("zone_I", 0, zone_I)
  elseif v.order == "Rfirst" then
    stage("zone_R", 0, zone_R)
    stage("zone_I", 3, zone_I)
  elseif v.order == "Ifirst" then
    stage("zone_I", 0, zone_I)
    stage("zone_R", 3, zone_R)
  else -- noR: industry and commerce first, residential at month 12
    stage("zone_I", 0, zone_I)
    stage("zone_C", 0, zone_C)
    stage("zone_R", 12, zone_R)
  end
  if v.order ~= "noR" then
    -- Commercial when its demand appears (Cs$ active demand > 0), at month 6 at the latest.
    stage("zone_C", 1, zone_C, { when = function(s) return snapnum(s, "dCs1") > 0 end, deadline = 6 })
  end

  -- Power.
  local function line_to_blocks(z2)
    step_net("PowerLine", ox + W + 1, oz + 1, ox + W + 1, z2, "line")
  end
  local function plant_adjacent(role)
    if role == "wind" then
      step_lot("wind", ox + W - 3, bz1(2), 0, "wind1")
      step_lot("wind", ox + W - 1, bz1(2), 0, "wind2")
      step_lot("wind", ox + W - 3, bz1(2) + 1, 0, "wind3")
      step_lot("wind", ox + W - 1, bz1(2) + 1, 0, "wind4")
    else
      step_lot(role, ox + W - 3, bz1(2), 0, "plant")
    end
    line_to_blocks(oz + 27)
  end
  if v.power == "coal_adj" then
    stage("power", 0, function() plant_adjacent("coal") end)
  elseif v.power == "wind_adj" then
    stage("power", 0, function() plant_adjacent("wind") end)
  elseif v.power == "gas_late" then
    stage("power", 6, function() plant_adjacent("gas") end)
  else -- coal_line: the plant far from every zone, one long line
    stage("power", 0, function()
      step_lot("coal", ox + W + 2, oz + 41, 0, "plant")
      line_to_blocks(oz + 44)
    end)
  end

  -- Water.
  local function pipes(blocks)
    step_net("Pipe", ox - 1, oz + 2, ox - 1, oz + 3 + 7 * (blocks - 1), "pipe_spine")
    local k = 0
    while k < blocks do
      step_net("Pipe", ox - 1, oz + 3 + 7 * k, ox + W, oz + 3 + 7 * k, "pipe" .. k)
      k = k + 1
    end
  end
  local function water(role)
    return function()
      step_lot(role, ox - 2, oz + 2, 0, role)
      pipes(4)
    end
  end
  if v.water == "tower" then
    stage("water", 3, water("tower"))
  elseif v.water == "pump" then
    stage("water", 3, water("pump"))
  elseif v.water == "late" then
    stage("water", 24, water("tower"))
  end
  if v.water ~= "none" then
    stage("water_treatment", 30, function()
      step_net("Pipe", ox + W, oz + 3, ox + W + 8, oz + 3, "pipe_treatment")
      step_lot("treatment", ox + W + 8, oz + 1, 0, "treatment", taken)
    end)
  end

  -- The neighbour connection: a road to the south edge (the dense variant: an avenue to the
  -- north edge too).
  stage("neighbour", 6, function()
    local _, h = city_size()
    step_net("Road", ox, oz + 28, ox, h - 1, "edge_road")
    if v.density == "high" then step_net("Avenue", ox + 10, 0, ox + 10, oz - 1, "edge_avenue") end
  end)

  -- Transit (dense variant): rail along the north edge, edge to edge, and a passenger station.
  if v.density == "high" then
    stage("transit", 8, function()
      local w = city_size()
      step_net("Rail", 0, oz - 3, w - 1, oz - 3, "rail")
      step_lot("rail_station", ox + 3, oz - 2, 1, "rail_station")
      step_lot("bus_station", ox + 26, oz + 29, 0, "bus_station")
    end)
  end

  -- Services in the civic strip.
  local cz = oz + 29
  local svc = {
    { "police", function() step_lot("police", ox + 2, cz, 0, "police") end },
    { "fire", function() step_lot("fire", ox + 6, cz, 0, "fire") end },
    { "clinic", function() step_lot("clinic", ox + 8, cz, 0, "clinic") end },
    { "school", function() step_lot("school", ox + 10, cz, 0, "school") end },
    { "garbage", function()
      step_net("Road", ox + W, oz + 28, ox + W + 10, oz + 28, "landfill_road")
      step_zone(14, ox + W + 3, oz + 22, ox + W + 8, oz + 27, "landfill")
    end },
    { "parks", function()
      step_lot("park", ox + 14, cz, 0, "park")
      step_lot("park_small", ox + 17, cz, 0, "park_small")
      step_lot("playground", ox + 19, cz, 0, "playground")
    end },
  }
  if v.services ~= "none" then
    local i = 1
    while svc[i] do
      local at = 7 + i
      if v.services == "early" then at = 1 end
      stage(svc[i][1], at, svc[i][2])
      i = i + 1
    end
    stage("hospital_library", 30, function()
      step_lot("hospital", ox + 22, cz, 0, "hospital", taken)
      step_lot("library", ox + 27, cz, 0, "library")
    end)
  end

  -- Month 18: the second neighbourhood south of the civic strip.
  stage("expand", 18, function()
    step_net("Road", ox, oz + 28, ox, oz + 42, "spine2")
    step_net("Road", ox, oz + 35, ox + W, oz + 35, "road5")
    step_net("Road", ox, oz + 42, ox + W, oz + 42, "road6")
    step_zone(R, ox + 1, oz + 36, ox + W, oz + 41, "R5")
    if v.power ~= "coal_line" then step_net("PowerLine", ox + W + 1, oz + 28, ox + W + 1, oz + 41, "line2") end
    if v.water ~= "none" then
      step_net("Pipe", ox - 1, oz + 24, ox - 1, oz + 38, "pipe_spine2")
      step_net("Pipe", ox - 1, oz + 38, ox + W, oz + 38, "pipe5")
    end
  end)

  -- Month 24: upzoning of the first residential block and the commercial blocks.
  stage("upzone", 24, function()
    if R < 3 then step_zone(R + 1, ox + 1, bz1(0), ox + 18, bz2(0), "R0up") end
    if C < 6 then step_zone(C + 1, ox + 19, bz1(0), ox + W, bz2(0), "C0up") end
  end)

  -- Money.
  if v.money == "hightax" then
    stage("taxes", 0, function() step_taxes({ all = 12 }, "taxes12") end)
  elseif v.money == "ordinances" then
    stage("ordinances", 6, function()
      local ids = {}
      local names = { "Neighborhood Watch", "Smoke Detectors", "Pro-reading", "Free Clinics" }
      local i = 1
      while names[i] do
        local id = ordinance_id(names[i])
        if id then table.insert(ids, id) end
        i = i + 1
      end
      step_ordinances(ids, true, "ordinance")
    end)
  end
  if v.money ~= "hightax" then
    -- Taxes kept sane (8..10%): every 6 months from month 6, +0.5% when the month lost money
    -- and residential demand is not negative, -0.5% when residential demand is negative.
    PLAY.tax = 9
    stage("tax_guard", 6, function(s)
      local inc, exp = snapnum(s, "month_income"), snapnum(s, "month_expense")
      if snapnum(s, "dR1") < 0 and PLAY.tax > 8 then
        PLAY.tax = PLAY.tax - 0.5
      elseif inc < exp and snapnum(s, "dR1") >= 0 and PLAY.tax < 10 then
        PLAY.tax = PLAY.tax + 0.5
      else
        return
      end
      step_taxes({ all = PLAY.tax }, "tax" .. PLAY.tax)
    end, { every = 6 })
  end

  -- Deliberate bankruptcy.
  if v.broke == "zero_tax" then
    stage("zero_tax", 0, function() step_taxes({ all = 0 }, "taxes0") end)
  elseif v.broke == "overspend" then
    stage("overspend", 1, function()
      step_lot("hospital", ox + 22, cz, 0, "hospital")
      step_lot("Up4x5_NuclearPowerPlant", ox + W + 2, oz + 41, 0, "nuclear")
      step_lot("CV4x4_CityCollege", ox + W + 8, oz + 1, 0, "college")
      step_lot("CV4x6_large-high-school", ox + W + 13, oz + 1, 0, "high_school")
    end)
  elseif v.broke == "underfund" then
    stage("underfund", 3, function()
      step_taxes({ all = 3 }, "taxes3")
      step_funding(all_departments(), 0, "funding0")
    end)
  end

  local months = argnum("months", v.months or 30)
  return {
    months = months,
    debt = v.debt,
    closes = v.closes,
    stages = stages,
    -- What a player expects after the run (the original's result says whether it did).
    expect = function(s)
      value("end.pop", snapnum(s, "pop"))
      -- The cities nobody moves into in the original (its own runs of this file, 2026-11-17 and
      -- 2026-11-18, .tasks/play-diff/city/original/city.*/result.txt and .tasks/step4/
      -- triage-original/city.*/result.txt; B0291): every hightax variant (12% on every tax
      -- ends with 0 people after 30 months, while its R lots are there) and broke_underfund
      -- (taxes 3% and every department funded 0% from month 3: no power production, no water
      -- capacity and 0 people after 48 months).
      local deserted = v.money == "hightax" or v.broke == "underfund"
      if v.order ~= "noR" or months > 14 then
        if deserted then
          expect_eq(snapnum(s, "pop"), 0, "population after " .. months .. " months (the original has none)")
        else
          expect(snapnum(s, "pop") > 0, "nobody moved in after " .. months .. " months")
        end
        expect(lots_of(s, "R") > 0, "no residential lot after " .. months .. " months")
      end
      expect(lots_of(s, "I") > 0, "no industrial lot after " .. months .. " months")
      if v.broke == "underfund" then
        expect_eq(snapnum(s, "power_prod"), 0, "power production of an unfunded city (the original has none)")
      else
        expect(snapnum(s, "power_prod") > 0, "no power production at the end")
      end
      expect(snapnum(s, "lots_powered") > 0, "no powered lot at the end")
      if v.broke == "underfund" then
        expect_eq(snapnum(s, "water_cap"), 0, "water capacity of an unfunded city (the original has none)")
      elseif v.water == "tower" or v.water == "pump" then
        expect(snapnum(s, "water_cap") > 0, "no water capacity at the end")
      end
      if not v.debt then expect(snapnum(s, "funds") >= 0, "a solvent plan ended in debt") end
    end,
  }
end

-- ----------------------------------------------------------------------------------------------
-- The cases.

local function variant_name(v)
  return v.order .. "_" .. v.power .. "_" .. v.water .. "_" .. v.services .. "_" .. v.density .. "_" .. v.money
end

local function build_cases()
  local cases = {}
  local vs = pairwise(AXES)
  local i = 1
  while vs[i] do
    local v = vs[i]
    local name = variant_name(v)
    if i == 1 then
      name = "canon"
      v.months = 48
    end
    table.insert(cases, { name = name, v = v })
    i = i + 1
  end
  local broke = { "zero_tax", "overspend", "underfund" }
  i = 1
  while broke[i] do
    local v = { order = "RI", power = "coal_adj", water = "tower", services = "normal", density = "low",
      money = "sane", debt = true, broke = broke[i], months = 48 }
    -- Overspending reaches debt around month 44 (both binaries): run on to see loans and the end.
    if broke[i] == "overspend" then v.months = 72 end
    -- The original closes the overspending city in debt: month 53 is the last one it plays, then
    -- the date and the city are gone (its own run, scenarios/evidence/original-stage1/
    -- city.broke_overspend/steps.txt: `sc4test.dump -> nil "no\scity"` at frame 4401).
    if broke[i] == "overspend" then v.closes = true end
    table.insert(cases, { name = "broke_" .. broke[i], v = v })
    i = i + 1
  end
  i = 1
  while cases[i] do
    cases[i].run = function(c)
      local a = 1
      while AXES[a] do
        value("axis." .. AXES[a][1], c.v[AXES[a][1]])
        a = a + 1
      end
      if c.v.broke then value("axis.broke", c.v.broke) end
      run_plan(build_plan(c.v))
    end
    i = i + 1
  end
  return cases
end

main(function()
  run_family("city", build_cases(), {
    compare_original = true,
    open = function() return play_new_city(argval("region", "Timbuktu"), argval("size", "small")) end,
  })
end)
