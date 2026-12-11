-- scenarios/diff/hunt_adv_popup.lua: which advisor popups come up, and when, in a young town.
--   Every advisor checks a few of its advices each day, round-robin over its list. An advice whose
--   Lua trigger holds becomes active; an active advice above the popup priority threshold is
--   shown as a modal advisor popup when popup dialogs are enabled, otherwise it only goes to the
--   news ticker and the advisor panel. The triggers read the globals each advisor refreshes
--   (population, demand, funds, income, power and water use, mayor rating, tax rates), so the
--   popups that appear, their order and the month they appear in replay the advisor round-robin,
--   the advice timeouts and frequencies, and the values behind each trigger.
--   Popups are left enabled for the whole run. Each modal that comes up is recorded (the month,
--   the day, the advisor popup's size or the other modal's window id) and closed by the popup's
--   Close button, or Esc for anything else; the speed is set again afterwards.
-- Cases (the first is the clean one: later cases start from a different random state):
--   town: coal plant, road, residential, commercial and industrial zones; six months.
--   high_tax: the same town with every tax rate at 20 percent from the start, so the finance and
--     city planning advisors have something to say about taxes and the mayor rating.
-- Values: every modal (month, day, kind and size), the number of modals per month, and a
--   snapshot each month so a different popup can be told apart from a different city.
-- Run: tools/sc4diff.py scenarios/diff/hunt_adv_popup.lua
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
  "hunt_adv_popup.high_tax",
  "hunt_adv_popup.town",
})

local ADVISOR_WIN = "0x4a9db60c"
local ADVISOR_CLOSE = "0x4a9db60c/0x00000005/0x00000001"

-- The window tree (untraced, so polling it often adds nothing to the step trace): the modal nest
-- count, the modal window id, and the advisor popup's size when it is on screen.
local function tree_state()
  local t = port("ui_tree")
  if type(t) ~= "string" then return 0, "-", nil, nil end
  local _, _, n, id = string.find(t, "modal=(%d+):(%S*)")
  local _, _, w, h = string.find(t, "w %d+ " .. ADVISOR_WIN .. " %S+ e=%d %-?%d+ %-?%d+ (%-?%d+) (%-?%d+)")
  return tonumber(n) or 0, id or "-", w, h
end

local SEEN = 0

-- Records the modal on screen, if any, then closes it. true when there was one.
local function take_modal(tag, month)
  local nest, id, w, h = tree_state()
  if nest == 0 and w == nil then return false end
  SEEN = SEEN + 1
  local _, _, d = sim_date()
  local key = tag .. ".modal" .. SEEN
  value(key .. ".month", month)
  value(key .. ".day", tostring(d))
  if w ~= nil then
    value(key .. ".win", "advisor " .. w .. "x" .. h)
  else
    value(key .. ".win", "other " .. id)
  end
  local k = 0
  while k < 6 do
    local n2, _, w2 = tree_state()
    if n2 == 0 and w2 == nil then break end
    local ok = nil
    if w2 ~= nil then ok = port("click", ADVISOR_CLOSE) end
    if not ok then port("key", "esc") end
    frames(3)
    k = k + 1
  end
  value(key .. ".closed", tostring(k < 6))
  call("SimSpeedFast")
  return true
end

-- One game month with popups enabled, as advance_month plays it (stops on day 10 of the next
-- month), closing and recording every modal on the way. Returns whether the month moved.
local function popup_month(tag, month)
  local y0, m0 = sim_date()
  if y0 == nil then return false end
  local start = y0 * 12 + m0
  local before = SEEN
  call("SetPopupModalDialogsEnabled", true)
  call("SimSpeedFast")
  local n = 0
  local moved = false
  while n < 30000 do
    frames(4)
    n = n + 4
    take_modal(tag, month)
    local y, m, d = sim_date()
    if y ~= nil and y * 12 + m > start then
      moved = true
      if y * 12 + m > start + 1 or (d or 99) >= 10 then break end
    end
  end
  call("SimSpeedPause")
  frames(2)
  take_modal(tag, month)
  call("SetPopupModalDialogsEnabled", false)
  value(tag .. ".m" .. month .. ".modals", SEEN - before)
  if not moved then note(tag .. ": month " .. month .. " did not complete") end
  return moved
end

-- Coal plant, road x=11, residential zone east of it, commercial and industrial zones west.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(4, 7, 6, 10, 22, "zoneC")
  step_zone(8, 7, 24, 10, 40, "zoneI")
end

local function play(name, tax, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    SEEN = 0
    build_town()
    if tax then step_taxes({ all = tax }, "taxes") end
    snapshot("m00")
    local k = 1
    while k <= months do
      if not popup_month("pop", k) then break end
      snapshot(string.format("m%02d", k))
      k = k + 1
    end
    value("pop.total_modals", SEEN)
    leave_city()
  end)
end

main(function()
  play("hunt_adv_popup.town", nil, 6)
  play("hunt_adv_popup.high_tax", 20, 6)
end)
