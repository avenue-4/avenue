-- scenarios/diff/sim_d20_missing_care.lua: the balanced 24-month town without health or education.
-- Same town as sim_d20_balanced, but case "no_clinic" leaves out the clinic, "no_school" leaves out
-- the school and "no_either" both. The original computes health quality and education quality from
-- the covered population of each building, so EQ, HQ, life expectancy-driven growth and the monthly
-- expense compare how the town evolves without them over two years.
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d20_missing_care.no_clinic",
  "sim_d20_missing_care.no_either",
  "sim_d20_missing_care.no_school",
})

local COAL = tonumber("02000002", 16)


-- Quarterly values: the snapshot lines plus the figures the simulation derives each month.
local function quarter_values(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".powered", snapnum(s, "powered"))
  value(tag .. ".unpowered", snapnum(s, "unpowered"))
  value(tag .. ".watered", snapnum(s, "watered"))
  value(tag .. ".unwatered", snapnum(s, "unwatered"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  return s
end

-- Town: coal plant 7..10 x 2..5, road x=11 and x=21 (z 6..40), R zone x 12..15, I zone x 7..10,
-- water pipe x=16 with a tower at 17,6. Services stand beside the east road, one per row.
-- `skip` names the roles left out ("power", "water", "police", "fire", "clinic", "school").
local function build_town(skip)
  if not skip.power then step_lot("coal", 7, 2, 0, "plant") end
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  if not skip.water then
    step_net("Pipe", 16, 6, 16, 40, "pipe")
    step_lot("tower", 17, 6, 0, "tower")
  end
  local rows = { { "police", 9 }, { "fire", 13 }, { "clinic", 17 }, { "school", 21 } }
  local i = 1
  while rows[i] do
    local role, z = rows[i][1], rows[i][2]
    if not skip[role] then
      local lot = lot_named(PLAY.LOTS[role])
      step_lot(role, 21 - lot.w, z, 0, role)
    end
    i = i + 1
  end
end

-- 24 months, a snapshot every quarter.
local function run_24(first)
  local k = first
  while k <= 24 do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    if math.mod(k, 3) == 0 then quarter_values(string.format("q%02d", k)) end
    k = k + 1
  end
  return true
end

local function play(name, skip, setup)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    build_town(skip)
    if setup then setup() end
    quarter_values("m00")
    run_24(1)
    leave_city()
  end)
end


main(function()
  play("sim_d20_missing_care.no_clinic", { clinic = true }, nil)
  play("sim_d20_missing_care.no_school", { school = true }, nil)
  play("sim_d20_missing_care.no_either", { clinic = true, school = true }, nil)
end)
