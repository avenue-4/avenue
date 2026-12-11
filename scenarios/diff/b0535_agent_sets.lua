-- scenarios/diff/b0535_agent_sets.lua (B0535): the simulator's agent sets of a new small city, right after it opens
-- and after one sim month. The original keeps each set in the tree order of its agents' target addresses, not in a
-- fixed class order (scenarios/evidence/original-sim-order: the same agents come in another order in a loaded city),
-- so this case compares the members of every set and phase with the original's recording (q_agents.new there:
-- name, flags, enabled), as sorted lists. Their order is compared between runs of the port and thread counts in
-- crates/sc4test/tests/determinism.rs.
-- Original side: the runner's probe tie_agents (evidence q_agents.lua, the same recipe); the port's probe is
-- sc4test.agents.
-- Run: tools/sc4diff.py scenarios/diff/b0535_agent_sets.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local EVIDENCE = SC4L.dir .. "/../evidence/original-sim-order/q_agents.bigcity+newcity.load+m1.txt"
local IS_PORT = sc4test ~= nil and sc4test.binary == "port"

local function words(s)
  local t, i = {}, 1
  while true do
    local a, b, w = string.find(s, "(%S+)", i)
    if not a then break end
    table.insert(t, w)
    i = b + 1
  end
  return t
end

local function sorted(t)
  table.sort(t)
  return table.concat(t, " ")
end

--- The original's sets of one phase (`new.load`, `new.m1`): set index -> sorted `name/flags/enabled` list.
local function original_sets(tag)
  local f = io.open(EVIDENCE, "r")
  if not f then return nil end
  local sets = {}
  for line in f:lines() do
    local _, _, t, set, class, rest = string.find(line, "^(%S+) set=(%d+) pos=%d+ (%S+)(.*)$")
    if t == tag then
      local _, _, name = string.find(rest, "name=(%S+)")
      local _, _, flags = string.find(rest, "flags=(%x+)")
      local _, _, enabled = string.find(rest, "enabled=(%d)")
      local k = tonumber(set)
      if not sets[k] then sets[k] = {} end
      table.insert(sets[k], (name or class) .. "/" .. tostring(flags) .. "/" .. tostring(enabled))
    end
  end
  f:close()
  local out = {}
  for k, v in pairs(sets) do out[k] = sorted(v) end
  return out
end

--- Records the port's sets of one phase and, on the port, compares their members with the original's.
local function agents(tag)
  if not port_has("agents") then return end
  local want = nil
  if IS_PORT then
    want = original_sets(tag)
    if not expect(want ~= nil, "the original's recording " .. EVIDENCE .. " is readable") then return end
  end
  local i = 0
  while i <= 10 do
    local list, why = port("agents", i)
    if list == nil then
      fail_at(1, tag .. " set " .. i .. ": " .. tostring(why))
      return
    end
    local got = sorted(words(list))
    value(tag .. ".set" .. i, list)
    if want then
      expect_eq(got, want[i] or "", tag .. " set " .. i .. ": the original's members (sorted)")
    end
    i = i + 1
  end
end

main(function()
  case("b0535.agent_sets", function()
    call("SetPopupModalDialogsEnabled", false)
    if not play_new_city("Timbuktu", "small") then return end
    call("SimSpeedPause")
    agents("new.load")
    call("SimSpeedPause")
    if not advance_month() then return fail_at(1, "the month did not complete") end
    call("SimSpeedPause")
    frames(5)
    agents("new.m1")
    leave_city()
  end)
end)
