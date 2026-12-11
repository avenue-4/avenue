-- scenarios/diff/hunt_hard_reload.lua: a growing town that is saved, left and loaded again must
-- go on as if it had never been saved.
--
-- Why: on SaveCity every simulator of the original writes its own state (the budget's departments,
-- line items and loans, the demand simulator's caps and history, the simulator clock's date and
-- interval timers, the developers' queues, the zones and lots) and on LoadCity reads it back. What
-- is not written is rebuilt by the first passes after the load; the plumbing simulator's watered
-- counts, for example, read 0 until its next monthly pass. The months after the load then run from
-- the restored state. If the port leaves a field out of the save, writes it with another width,
-- rebuilds it on load instead of reading it, or reads it into the wrong member, the difference
-- shows right after the load (the `post` rows) or in the months that follow.
-- The other reload scenarios compare only power and water (reload_sims) or the props
-- (reload_props). This one compares every snapshot field and every budget row, and goes on growing
-- for four months so that a slow drift has time to show.
--
-- The town uses the layout of sim_d2_funding, plus commerce:
--   a coal plant on 9..12 x 12..15;
--   a road x = 11, z 16..50;
--   residential x 12..15, z 16..44;
--   light industry x 7..10, z 16..40;
--   commerce x 12..15, z 45..50;
--   a pipe x = 13, z 15..44, and a water tower at 13,15.
-- Steps: three months of growth, then the rows `pre`; SaveCity, QuitCity, then LoadCity of the
-- same name with popups on for the settle frames (the power and plumbing simulators start only on
-- the terrain's edges-reconciled message, as in reload_sims); the rows `post`; four more months,
-- with the rows taken every month.
-- One case per file: only the first case of a file starts from a clean random state.
-- Run: tools/sc4diff.py scenarios/diff/hunt_hard_reload.lua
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
original_gate({ "hunt_hard_reload.continue" })

-- The budget rows of one dump (totals, departments, line items) as values; the snapshot keeps
-- only five of the totals.
local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".budget", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".budget", "dump unreadable")
    return
  end
  for line in f:lines() do
    local _, _, w, a, b = string.find(line, "^(%a+) (%S+) ?(%S*)")
    if w == "budget" or w == "dept" then
      value(tag .. "." .. w .. "." .. a, line)
    elseif w == "line" then
      value(tag .. ".line." .. a .. "." .. b, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  budget_rows(tag)
  value(tag .. ".funds", play_funds())
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  return s
end

local function run_months(first, last, prefix)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look(prefix .. k)
    k = k + 1
  end
  return true
end

-- SaveCity, QuitCity true, LoadCity of the same name, with popup dialogs on for the settle frames
-- (the reenter of reload_sims).
local function reenter(name)
  value("save.status", call("SaveCity"))
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  frames(5)
  return true
end

main(function()
  case("hunt_hard_reload.continue", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_zone(4, 12, 45, 15, 50, "zone.C")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    if not run_months(1, 3, "m") then return end
    local _, name = call("GetCityName")
    name = name or "Playville"
    value("city.name", tostring(name))
    look("pre")
    if not reenter(name) then return end
    look("post")
    run_months(4, 7, "m")
    leave_city()
  end)
end)
