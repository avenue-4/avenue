-- scenarios/regress/sat_13_education_health_coverage.lua: a school and a clinic cost upkeep every month and lift the
-- education and health quotients of the town they serve.
--   four towns of the same layout (a coal plant, two roads, homes, dirty industry, a pipe and a tower, a police
--   station, a fire station) differing only in what stands beside the east road: a clinic and a school (balanced),
--   no school, no clinic, neither. Each is run for twelve months with a snapshot at the end of months 3 and 12:
--     balanced, no_school, no_clinic, no_either: one case per town, checking the service lots that stand and that
--       the town has people at month 12;
--     services_cost_and_lift_quotients: the four towns compared with each other.
-- Behaviour: a school and a clinic are one building each and each adds a fixed upkeep to the monthly expense (the same
--   amount from the first month on, whatever the town's size); with the school the average education quotient (EQ) of
--   the town ends higher than without it, with the clinic the average health quotient (HQ) ends higher than without it,
--   whichever of the other service the town has.
-- Why: the towns and their steps are those of diff/sim_d20_missing_care.lua and diff/sim_d20_balanced.lua, whose values
--   the original game produced twice (evidence/original-snapshots/sim_d20_balanced.default.txt and
--   sim_d20_missing_care.no_school.txt, .no_clinic.txt, .no_either.txt): month expense 1372, 972, 972 and 572 from month 3
--   on (400 for each service); month 12 EQ 31.4, 19.8, 30.1, 19.8 and HQ 30.7, 27.6, 23.9, 19.4 for balanced, no school,
--   no clinic and neither; 223, 274, 209 and 248 people. Only the orderings and the exact upkeep are checked here.
-- Port only (the dump's EQ, HQ and budget lines are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_13
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- What each town reads at the end of month 12 (and its month 3 expense), filled by the town cases.
local TOWNS = {}

-- Town: coal plant 7..10 x 2..5, road x = 11 and x = 21 (z 6..40), R zone x 12..15, I zone x 7..10, water pipe x = 16
-- with a tower at 17,6. Services stand beside the east road, one per row; `without` names the roles left out.
local function build_town(without)
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  local rows = { { "police", 9 }, { "fire", 13 }, { "clinic", 17 }, { "school", 21 } }
  local i = 1
  while rows[i] do
    local role, z = rows[i][1], rows[i][2]
    if not without[role] then
      local lot = lot_named(PLAY.LOTS[role])
      step_lot(role, 21 - lot.w, z, 0, role)
    end
    i = i + 1
  end
end

-- One town over twelve months; `want` is how many service lots stand beside the east road (the box 17..20 x 9..24
-- holds nothing else).
local function play(name, without, want)
  case("regress.sat_13_education_health_coverage." .. name, function()
    if not port_has("dump") then return skip("port only: EQ, HQ and the budget are read from the state dump") end
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town(without)
    expect_eq(count("Building", 17, 9, 20, 24), want, "service lots standing beside the east road")
    local res = {}
    local k = 1
    while k <= 12 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. k)
        return
      end
      if k == 3 then
        local s = snapshot("m03")
        if not s then return end
        res.expense3 = snapnum(s, "month_expense")
      elseif k == 12 then
        local s = snapshot("m12")
        if not s then return end
        res.expense12 = snapnum(s, "month_expense")
        res.eq = snapnum(s, "eq")
        res.hq = snapnum(s, "hq")
        res.pop = snapnum(s, "pop")
      end
      k = k + 1
    end
    expect(res.pop > 0, "nobody lives in the town after twelve months")
    expect(res.eq > 0, "the education quotient is " .. res.eq .. " in a town with people")
    expect(res.hq > 0, "the health quotient is " .. res.hq .. " in a town with people")
    expect_eq(res.expense12, res.expense3, "the monthly expense changed between month 3 and month 12")
    value("eq", res.eq)
    value("hq", res.hq)
    TOWNS[name] = res
    leave_city()
  end)
end

main(function()
  play("balanced", {}, 4)
  play("no_school", { school = true }, 3)
  play("no_clinic", { clinic = true }, 3)
  play("no_either", { clinic = true, school = true }, 2)

  case("regress.sat_13_education_health_coverage.services_cost_and_lift_quotients", function()
    if not port_has("dump") then return skip("port only: EQ, HQ and the budget are read from the state dump") end
    local b, ns, nc, ne = TOWNS.balanced, TOWNS.no_school, TOWNS.no_clinic, TOWNS.no_either
    if not expect(b ~= nil and ns ~= nil and nc ~= nil and ne ~= nil, "a town of the four did not finish its twelve months") then
      return
    end
    -- Upkeep: a fixed amount per service, the same in the third and in the twelfth month.
    expect(ne.expense3 > 0, "the town without services has no expense at all")
    expect_eq(ns.expense3 - ne.expense3, nc.expense3 - ne.expense3, "the clinic and the school cost the same upkeep")
    expect(ns.expense3 > ne.expense3, "the clinic added no upkeep: " .. ns.expense3 .. " against " .. ne.expense3)
    expect(nc.expense3 > ne.expense3, "the school added no upkeep: " .. nc.expense3 .. " against " .. ne.expense3)
    expect_eq(b.expense3 - ns.expense3, nc.expense3 - ne.expense3, "the school's upkeep next to the clinic")
    expect_eq(b.expense3 - nc.expense3, ns.expense3 - ne.expense3, "the clinic's upkeep next to the school")
    expect_eq(b.expense12 - ns.expense12, b.expense3 - ns.expense3, "the school's upkeep in month 12")
    -- Education quotient: higher with the school, with or without the clinic.
    expect(b.eq > ns.eq, "EQ with the school " .. b.eq .. " is not above the town without it " .. ns.eq)
    expect(nc.eq > ne.eq, "EQ with the school " .. nc.eq .. " is not above the town without it " .. ne.eq)
    -- Health quotient: higher with the clinic, with or without the school.
    expect(b.hq > nc.hq, "HQ with the clinic " .. b.hq .. " is not above the town without it " .. nc.hq)
    expect(ns.hq > ne.hq, "HQ with the clinic " .. ns.hq .. " is not above the town without it " .. ne.hq)
  end)
end)
