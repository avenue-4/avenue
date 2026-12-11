-- scenarios/lua/ui.lua: the UI crawler's actions (.tasks/drafts/ui-crawler.md), loaded with
-- use("ui") after the prelude. Each action is player input through sc4test's synthetic OS input
-- (the port: crates/sc4test/src/ui.rs; the original: the e2e dylib's same entries), addressed by
-- window id, never by pixel, so a case means the same thing in both binaries.
--
-- Action syntax (one token, no spaces):
--   click:<target>                      left click at the centre of the window (target: id or a/b/c ids)
--   rclick:<target>                     right click there
--   key:<name>                          press and release (esc, enter, delete, f1, ctrl+s, ...)
--   map:<L|R>:<dx>:<dz>                 click on the cell (dx, dz) from the one under the view's centre
--   mapdrag:<L|R>:<dx0>:<dz0>:<dx1>:<dz1>   drag between two cells (offsets from the centre)
--   wait:<frames>                       let frames pass

UI = {}

local BUTTONS = { L = "left", R = "right", M = "middle" }

--- Frames until the scheduled input is delivered, then `n` more (default 10).
function ui_settle(n)
  wait_until(function() return (port("input_pending") or 0) == 0 end, 30, 600)
  frames(n or 10)
end

local function split(s, sep)
  local out = {}
  local pat = "[^" .. sep .. "]+"
  for t in string.gfind(s, pat) do table.insert(out, t) end
  return out
end
UI.split = split

-- The cell under the centre of the 3D view (sc4test.map_center), else the city's centre.
local function centre()
  local w, h = city_size()
  local x, z = port("map_center", w, h)
  if type(x) == "number" then return x, z end
  return math.floor(w / 2), math.floor(h / 2)
end

--- Runs one action; returns ok (true or nil) and a detail string.
function ui_do(action)
  if not port_has("click") then return nil, "no sc4test UI entries in this binary" end
  local p = split(action, ":")
  local kind = p[1]
  local ok, a, b
  if kind == "click" or kind == "rclick" then
    local t = string.sub(action, string.len(kind) + 2)
    local target = t
    if not string.find(t, "/", 1, true) then target = tonumber(t) or tonumber(string.sub(t, 3), 16) end
    if kind == "click" then ok, a, b = sc4test.click(target) else ok, a, b = sc4test.click(target, "right") end
  elseif kind == "key" then
    ok, a = sc4test.key(p[2])
  elseif kind == "map" then
    local cx, cz = centre()
    ok, a, b = sc4test.map_click(cx + tonumber(p[3]), cz + tonumber(p[4]), BUTTONS[p[2]] or "left")
  elseif kind == "mapdrag" then
    local cx, cz = centre()
    ok, a, b = sc4test.map_drag(cx + tonumber(p[3]), cz + tonumber(p[4]), cx + tonumber(p[5]), cz + tonumber(p[6]), BUTTONS[p[2]] or "left", 8)
  elseif kind == "wait" then
    frames(tonumber(p[2]) or 10)
    return true, "waited"
  else
    return nil, "unknown action " .. action
  end
  if ok then
    ui_settle(10)
    if a then return true, tostring(a) .. "," .. tostring(b) end
    return true, ""
  end
  return nil, tostring(a)
end

--- Opens the case's base: "region:<Region>" or "city:<Region>/<City>". true on success.
function ui_base(base)
  local p = split(base, ":")
  if p[1] == "region" then
    -- The original runs each case in a new process; the port's worker keeps the region screen of
    -- the case before (a dialog left open stays open). Another region and back rebuilds it, so the
    -- case starts from the same fresh screen in both.
    if sc4test and sc4test.binary == "port" and p[2] ~= "Timbuktu" then
      if not open_region("Timbuktu") then return false end
    end
    return open_region(p[2])
  elseif p[1] == "city" then
    local _, _, region, city = string.find(p[2] or "", "^(.-)/(.*)$")
    if not region then return false end
    if not open_region(region) then return false end
    if not enter_city(city, "any") then return false end
    call("SimSpeedPause")
    frames(5)
    return true
  end
  fail_at(2, "unknown base " .. tostring(base))
  return false
end

--- The modal nest count of the current window tree (0 without the UI entries).
function ui_modal_nest()
  local t = port("ui_tree")
  if not t then return 0 end
  local _, _, n = string.find(t, "modal=(%d+):")
  return tonumber(n) or 0
end
