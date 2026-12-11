-- scenarios/lua/mayor.lua: the mayor robot (use("mayor") after use("play")). It plays a city the
-- way a person does, for long runs, to VALIDATE the port (crashes, leaks, panics, broken saves).
-- The robot itself is port-side validation: its brain and its eyes are sc4test, so it decides
-- only in the port. tools/sc4mayor2script.py turns its decision log into a FIXED scenario (no
-- reads that drive decisions) in scenarios/diff/, which is the one that runs in both binaries.
--
-- The brain is Rust (crates/sc4test/src/mayor: mind.rs the mind map and the game's facts it
-- relies on, plan.rs the plan and the rules, route.rs A*); this file is the hands. Every month
-- (after play.lua's advance_month and snapshot) the hands ask sc4test.mayor_plan for the month's
-- actions. The brain reads the city again (networks, zones, lots and their road access, terrain,
-- water, the power and water grids, coverage, congestion, the region's tiles across each edge,
-- the neighbour connections), keeps its plan (the town site, the trunk road to the region,
-- districts of blocks) and answers an ordered list, each action with its cause:
--   1. outside:   a new city's trunk road from the town onto a map edge that has a region tile
--                 across, dragged onto the border going out (the neighbour connection; the hands
--                 confirm the game's dialog, mayor_edge);
--   2. connected: trunk runs not built, roads the region does not reach, lots without connected
--                 frontage get roads (A*);
--   3. power:     a plant with connected frontage next to the industry, another one past 85% of
--                 production, power lines to zones no plant's wires reach;
--   4. water:     a pump with frontage 20+ cells from industry and plants once people live here,
--                 pipes under the built roads, a water tower when the pump gives nothing;
--   5. demand:    a class whose zoned blocks have filled up gets the next block of its
--                 district, its roads first (R and I: a street every 7 cells off the trunk and
--                 6-deep blocks between two streets; C: a loop of road around a 3-deep block
--                 along the trunk; I near the edge, R 10+ cells from it), the highest active
--                 demand among those; the start zones homes, jobs, then shops;
--   6. services:  fire, police, clinic, school, hospital where coverage is low, on sites with
--                 connected frontage; a fire with no station near gets one;
--   7. traffic:   a congested street becomes a road, a congested district gets its loop road;
--   8. money:     a bond near bankruptcy, taxes by the runway (lower while the funds last ten
--                 years, higher under three), funding in debt.
-- Each action is carried out by the actuators below (the command, or input:ui the player's
-- route), checked (the command's status, the buildings on a lot, the connection made) and
-- reported with sc4test.mayor_done; when one fails the brain is asked once more that month.
-- Without the brain (the plain sc4app binary, the original) the robot is blind: it logs `blind`
-- and only plays the clock and the exploration.
--
-- The decision log: one line per decision, `D <month> <yyyy-mm-dd> <action> <args...> | <cause>`,
-- to `mlog:<path>` (default <result>.mayor.log) and as `value <case>.d.<n>` lines. Actions and
-- their args are exactly what the fixed script replays (tools/sc4mayor2script.py):
--   net <kind> x1 z1 x2 z2 [edge] | zone <zone> x1 z1 x2 z2 | lot <catalog name> x z facing |
--   tax <rate> | bond <n> | funding <fraction> | demolish x1 z1 x2 z2 | savecheck
--   (and observations that replay as nothing: fire_seen, uifail, blind). Other lines: `M` (the
--   month), `K` (the metrics: population, % of zoned cells powered, % of lots with road access
--   by the game's own cache, frontage by the rule, connections, demand, funds), `A` (the ASCII
--   minimap every `map_every:` months, default 12; the last one also goes to `ascii:<path>`,
--   default <mlog>.ascii), `B` (the brain's notes), `EDGE`, `FAIL`, `UIFAIL`, `X`, `C`, `S`.
--
-- Input mode (input:cmd, the default; input:ui): ui carries each action out the way a player
-- does, through sc4test's synthetic input (scenarios/lua/ui.lua) along the named routes of
-- scenarios/lua/ui_routes.lua: Mayor tab, build bar button, submenu button, catalog item, then a
-- drag (networks, zones, terrain) or a click (lots, trees) on the cells with the view panned
-- there; taxes, bonds and funding through the budget window. Every action checks its effect
-- (network occupants, zoned corners, buildings, trees, altitude, tax rates, funds); a UI path
-- that fails logs `UIFAIL <action> <why>` (a UI bug candidate) and falls back to the direct
-- command so the game goes on. The neighbour connection always takes the UI path (no command
-- makes one).
--
-- Pace (pace:<ms>): frames between actions (about 33 ms each), for watching it play.
-- Screenshots (shots:<m1,m2,...>): sc4test.shot at those months, the camera on the town. The
-- headless kernel writes the frame after the call (lib.rs Kernel::frame; with SC4TEST_GPU=1 the
-- wgpu driver composes the 3D view into it, the null driver leaves it black) into the dump
-- directory (`--trace DIR` keeps it); the game window build installs the entry but writes nothing.

use("ui")

MAYOR = {}
local M = MAYOR


-- ----------------------------------------------------------------------------------------------
-- The log.

local function ymd()
  local y, m, d = sim_date()
  if not y then return "-" end
  return string.format("%04d-%02d-%02d", y, m, d)
end

local function mlog_line(s)
  if not M.logf then return end
  M.logf:write(s, "\n")
  M.logf:flush()
end

--- Logs one decision: action word, args (a list), cause (free text).
function mayor_log(action, args, cause)
  M.n = M.n + 1
  local a = ""
  local i = 1
  while args and args[i] ~= nil do
    a = a .. " " .. string.gsub(tostring(args[i]), " ", "_")
    i = i + 1
  end
  local line = "D " .. M.month .. " " .. ymd() .. " " .. action .. a .. " | " .. (cause or "")
  mlog_line(line)
  value("d." .. M.n, line)
end

local function uifail(action, why)
  M.uifails[action .. " " .. why] = (M.uifails[action .. " " .. why] or 0) + 1
  mlog_line("UIFAIL " .. action .. " " .. string.gsub(why, "\n", " "))
  value("uifail." .. action, why)
end

--- Watch mode: before an action the camera goes to its cell, as a player scrolls there
--- (View3DWin's SetViewTarget "cell" x z, 0x1007078c3), at the zoom level that suits WHAT the
--- robot does there (the Zoom<n> commands the zoom keys and buttons send; owner 2026-11-18: the
--- zoom follows the action, it is not a pattern, and 5 is too close): a long road or zone drag
--- far (1), a short one or a zone mid (2), a building, a fire or a lot going up close (3), a
--- tree emoji mid (2, to see all of it), the city overview far (1). `zoom:<0-5>` pins one level;
--- `zoom:auto` (the --watch default) uses the table. Every level used counts as coverage
--- (`camera_zoom_<n>`, the renderer drawn at that level). Without zoom the camera stays put.
local ZOOM_FOR = { overview = 1, net = 2, zone = 2, lot = 3, fire = 3, grow = 3, emoji = 2 }
local function look_at(x, z, kind, span)
  if not M.zoom then return end
  local level = M.zoom
  if M.zoom == "auto" then
    level = ZOOM_FOR[kind or "net"] or 2
    -- A drag longer than about a screen at zoom 2: from further out, so all of it shows.
    if (kind == "net" or kind == "zone") and (span or 0) > 20 then level = 1 end
    M.cam_n = (M.cam_n or 0) + 1
    if math.mod(M.cam_n, 11 + math.mod(M.seed, 5)) == 0 then
      call("RotateCW")
      local c = M.cov.camera_rotate_auto or { ran = 0, fail = 0, last = "RotateCW (zoom:auto)" }
      c.ran = c.ran + 1
      M.cov.camera_rotate_auto = c
    end
  end
  call("SetViewTarget", "cell", math.floor(x), math.floor(z))
  if level ~= M.cam_level then
    local st = call("Zoom" .. level)
    local key = "camera_zoom_" .. level
    local c = M.cov[key] or { ran = 0, fail = 0, last = "" }
    if st == 0 then c.ran = c.ran + 1; M.cam_level = level else c.fail = c.fail + 1 end
    c.last = "Zoom" .. level .. " status " .. tostring(st) .. " (" .. tostring(kind) .. ")"
    M.cov[key] = c
  end
  frames(2)
end
MAYOR.look_at = look_at

local function pace()
  local ms = argnum("pace", 0)
  if ms > 0 then frames(math.ceil(ms / 33)) end
end

-- ----------------------------------------------------------------------------------------------
-- Determinism: the seed only rotates the parcel order of a class (an LCG, no other randomness).

local function lcg(n)
  return math.mod(n * 1103515245 + 12345, 2147483648)
end

-- ----------------------------------------------------------------------------------------------
-- Actions. Each one logs its decision and runs either the direct command or the UI path.

local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- The View3DWin commands the tool buttons send (cSC4View3DWin command table, view3_d_win.rs).
local NET_TOOLS = { Road = "RoadTool", Street = "StreetTool", Avenue = "AvenueTool", Highway = "HighwayTool",
  Rail = "RailTool", LightRail = "LightRailTool", Subway = "SubwayTool", PowerLine = "PowerLinesTool", Pipe = "PipesTool" }
local ZONE_TOOLS = { [1] = "ZoneLowResidentialTool", [2] = "ZoneMediumResidentialTool", [3] = "ZoneHighResidentialTool",
  [4] = "ZoneLowCommercialTool", [5] = "ZoneMediumCommercialTool", [6] = "ZoneHighCommercialTool",
  [7] = "ZoneAgriculturalTool", [8] = "ZoneMediumIndustrialTool", [9] = "ZoneHighIndustrialTool", [14] = "ZoneLandfillTool" }

local function cmd_net(kind, x1, z1, x2, z2)
  local st = call("PlaceNetwork", NET_NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  return st
end

local function cmd_zone(z, x1, z1, x2, z2)
  local f0 = port("funds")
  local st, cost = call("PlaceZone", z, x1, z1, x2, z2)
  -- Invariant: while paused, PlaceZone charges exactly the cost it answers (prelude costed()).
  if f0 and st == 0 and type(cost) == "number" then
    local f1 = port("funds")
    if f1 and f0 - f1 ~= cost then
      fail_at(1, "PlaceZone funds delta " .. tostring(f0 - f1) .. " ~= cost " .. tostring(cost))
    end
  end
  return st
end

local function lot_size(name, facing)
  local lot = lot_named(name)
  if not lot then return nil end
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  return lot, w, d
end

local function cmd_lot(name, x1, z1, facing)
  local lot, w, d = lot_size(name, facing)
  if not lot then return nil end
  return call("PlaceLot", lot.id, x1 + math.floor(w / 2), z1 + math.floor(d / 2), facing, false, false)
end

-- UI (input:ui): the player's routes, window ids learned from the window tree after each click
-- (scenarios/lua/ui_routes.lua). A tool is a click on the Mayor tab, a build bar button, a
-- submenu button and the catalog item; the map part is a drag (or a click) on the cells, with
-- the view panned there first.
use("ui_routes")

--- A drag with the current tool from cell to cell, the way a hand does it: the view on the
--- cells, the cursor resting on the start for a turn (the tool's OnMouseMove picks the cell
--- under it before the press), one move per cell, the release, then the frames that apply it.
local function ui_drag(x1, z1, x2, z2)
  local ok, why = ui_show_cells(x1, z1, x2, z2)
  if not ok then return nil, "cells off screen: " .. tostring(why) end
  local sx, sy = ui_cell_point(x1, z1)
  sc4test.mouse(sx, sy)
  ui_settle(2)
  local steps = math.max(8, math.abs(x2 - x1) + math.abs(z2 - z1))
  local a
  ok, a = sc4test.map_drag(x1, z1, x2, z2, "left", steps)
  if not ok then return nil, "map_drag: " .. tostring(a) end
  ui_settle(10)
  return true
end

--- A click with the current tool on a cell, after the cursor rests on it (PlaceLot's
--- OnMouseMove 0x1003c0ca4 decides the fit and the facing; OnMouseDownL places only then).
local function ui_cell_click(x, z)
  local ok, why = ui_show_cells(x, z, x, z)
  if not ok then return nil, "cell off screen: " .. tostring(why) end
  local sx, sy = ui_cell_point(x, z)
  sc4test.mouse(sx, sy)
  ui_settle(3)
  local a
  ok, a = sc4test.map_click(x, z, "left")
  if not ok then return nil, "map_click: " .. tostring(a) end
  ui_settle(10)
  return true
end

--- Esc, as a player drops the tool when done.
local function ui_drop_tool()
  ui_do("key:esc")
  frames(2)
end

--- Runs `direct()` or, in input:ui, `via_ui()` first (true when it worked; else nil, why).
local function perform(action, via_ui, direct)
  if M.input == "ui" then
    if not port_has("click_item") then
      uifail(action, "no sc4test UI entries in this binary")
    else
      local ok, why = via_ui()
      if ok then return 0 end
      uifail(action, why or "?")
    end
  end
  return direct()
end

-- What a network drag leaves: network occupants, and the poles of a power line.
local NET_KINDS = { "Network", "PowerPole" }

local function box(x1, z1, x2, z2) return math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2) end

function mayor_net(kind, x1, z1, x2, z2, cause)
  mayor_log("net", { kind, x1, z1, x2, z2 }, cause)
  look_at((x1 + x2) / 2, (z1 + z2) / 2, "net", math.max(math.abs(x2 - x1), math.abs(z2 - z1)))
  local st = perform("net", function()
    local r = UIR.NET[kind]
    if not r then return nil, kind .. ": no menu item (the transport/utility catalogs have none)" end
    local bx1, bz1, bx2, bz2 = box(x1, z1, x2, z2)
    local n0 = count(NET_KINDS, bx1, bz1, bx2, bz2) or 0
    -- Already built end to end (a reloaded save that has it): a player drags nothing there.
    local cells = math.max(bx2 - bx1, bz2 - bz1) + 1
    if n0 >= cells and port("cell", x1, z1) == "network" and port("cell", x2, z2) == "network" then
      mlog_line("SEEN net " .. kind .. " already built: " .. n0 .. " network occupants on " .. cells .. " cells")
      return true
    end
    local ok, why = ui_pick(r[1], r[2], UIR.NET_TOOL)
    if not ok then return nil, kind .. " tool: " .. why end
    ok, why = ui_drag(x1, z1, x2, z2)
    ui_drop_tool()
    if not ok then return nil, kind .. ": " .. why end
    local n1 = count(NET_KINDS, bx1, bz1, bx2, bz2) or 0
    if n1 <= n0 then return nil, kind .. ": the drag placed nothing (network occupants " .. n0 .. " -> " .. n1 .. ")" end
    return true
  end, function() return cmd_net(kind, x1, z1, x2, z2) end)
  value("act." .. M.n, tostring(st))
  pace()
  return st
end

function mayor_zone(z, x1, z1, x2, z2, cause)
  mayor_log("zone", { z, x1, z1, x2, z2 }, cause)
  look_at((x1 + x2) / 2, (z1 + z2) / 2, "zone", math.max(math.abs(x2 - x1), math.abs(z2 - z1)))
  local st = perform("zone", function()
    local r = UIR.ZONE[z]
    if not r then return nil, "zone " .. z .. ": no menu item" end
    local f0 = port("funds")
    local ok, why = ui_pick(r[1], r[2], UIR.ZONE_TOOL)
    if not ok then return nil, "zone " .. z .. " tool: " .. why end
    ok, why = ui_drag(x1, z1, x2, z2)
    ui_drop_tool()
    if not ok then return nil, "zone " .. z .. ": " .. why end
    -- The corners and the middle of the box (a cell with a network under it reads "network",
    -- so not every sample can be a zone); zoning charges its cost (PlaceZone, prelude costed()).
    local bx1, bz1, bx2, bz2 = box(x1, z1, x2, z2)
    local pts = { { bx1, bz1 }, { bx2, bz2 }, { bx1, bz2 }, { bx2, bz1 }, { math.floor((bx1 + bx2) / 2), math.floor((bz1 + bz2) / 2) } }
    local zoned, seen = 0, ""
    local i = 1
    while pts[i] do
      local k = port("cell", pts[i][1], pts[i][2])
      if k == "zone" then zoned = zoned + 1 end
      seen = seen .. " " .. tostring(k)
      i = i + 1
    end
    local f1 = port("funds")
    if z ~= 0 and (zoned == 0 or (type(f0) == "number" and type(f1) == "number" and f1 >= f0)) then
      return nil, "zone " .. z .. ": the drag zoned nothing (samples" .. seen .. "; funds " .. tostring(f0) .. " -> " .. tostring(f1) .. ")"
    end
    if z == 0 and zoned > 0 then return nil, "dezone: " .. zoned .. " samples still zoned" end
    return true
  end, function() return cmd_zone(z, x1, z1, x2, z2) end)
  value("act." .. M.n, tostring(st))
  pace()
  return st
end

--- The catalog menu that lists lot `id` (hex): the menus of UIR.LOT_MENUS opened in turn,
--- the first whose catalog has it, remembered per lot.
local function lot_menu(id)
  M.lotmenu = M.lotmenu or {}
  if M.lotmenu[id] ~= nil then return M.lotmenu[id] end
  local i = 1
  while UIR.LOT_MENUS[i] do
    local m = UIR.LOT_MENUS[i]
    if ui_route_open(UIR.MENU[m]) and ui_catalog()[id] then
      M.lotmenu[id] = m
      return m
    end
    i = i + 1
  end
  M.lotmenu[id] = false
  return false
end

function mayor_lot(name, x1, z1, facing, cause)
  mayor_log("lot", { name, x1, z1, facing }, cause)
  look_at(x1 + 1, z1 + 1, "lot")
  local st = perform("lot", function()
    local lot, w, d = lot_size(name, facing)
    if not lot then return nil, name .. ": not in the lot catalog" end
    local id = string.format("%08x", lot.id)
    local m = lot_menu(id)
    if not m then return nil, name .. " (0x" .. id .. "): in none of the lot menus " .. table.concat(UIR.LOT_MENUS, ",") end
    local x2, z2 = x1 + w - 1, z1 + d - 1
    local b0 = count("Building", x1, z1, x2, z2) or 0
    local f0 = port("funds")
    local ok, why = ui_pick(m, id, UIR.LOT_TOOL)
    if not ok then return nil, name .. " tool: " .. why end
    ok, why = ui_cell_click(x1 + math.floor(w / 2), z1 + math.floor(d / 2))
    ui_drop_tool()
    if not ok then return nil, name .. ": " .. why end
    local b1 = count("Building", x1, z1, x2, z2) or 0
    if b1 <= b0 and b0 > 0 then
      -- The cells were taken (a reloaded save that has a lot there): PlaceLot refuses them the
      -- same way, so the UI did what the command would.
      mlog_line("SEEN lot " .. name .. " cells taken: " .. b0 .. " buildings already on them")
      return true
    end
    if b1 <= b0 then
      return nil, name .. ": the click placed nothing (buildings " .. b0 .. " -> " .. b1 .. ", funds " .. tostring(f0) .. " -> " .. tostring(port("funds")) .. ")"
    end
    return true
  end, function() return cmd_lot(name, x1, z1, facing) end)
  value("act." .. M.n, tostring(st))
  pace()
  return st
end

--- The budget window's expanded sheet on screen: the info panel's budget button, then the
--- expand button when the small sheet shows. true, or nil, why.
local function ui_budget_sheet()
  if ui_visible(UIR.BUDGET.taxes) then return true end
  if not ui_visible("0xaa3ac000") then
    local ok, why = ui_route_open(UIR.MENU.budget)
    if not ok then return nil, "budget: " .. why end
  end
  if not ui_visible(UIR.BUDGET.taxes) then
    local ok, d = ui_do("click:" .. UIR.BUDGET.expand)
    if not ok then return nil, "budget expand: " .. tostring(d) end
  end
  if not ui_visible(UIR.BUDGET.taxes) then return nil, "the budget sheet shows no taxes button " .. UIR.BUDGET.taxes end
  return true
end

--- The budget sheet off the screen: another info panel page (0x15200003, ShowMayorSubPanel
--- hides the others); the budget button itself only shows its page again.
local function ui_budget_close()
  if ui_visible("0xaa3ac001") or ui_visible("0xaa3ac000") then ui_do("click:0xe9889775/0x15200003") end
  frames(2)
end

--- Keys as one burst of OS input (each key a turn after the one before), then the frames
--- that deliver them: typing in a modal dialog must not take thousands of frames (the
--- headless kernel's watchdog ends a modal that runs that long, crates/gzwin/src/headless.rs).
local function key_burst(keys)
  local i = 1
  while keys[i] do
    local ok, d = sc4test.key(keys[i])
    if not ok then return nil, "key " .. keys[i] .. ": " .. tostring(d) end
    i = i + 1
  end
  ui_settle(1)
  return true
end

--- A click on a window of an open dialog, delivered with one frame after it.
local function dialog_click(target)
  local ok, d = sc4test.click(target)
  if not ok then return nil, "click " .. target .. ": " .. tostring(d) end
  ui_settle(1)
  return true
end

--- Every tax rate to `rate` the way a player does: the taxes window (budget page 0, modal), each
--- of its twelve rate fields (cGZWinTextEdit 0x100 + i: End, the old text erased, the new one
--- typed; the field's kill focus parses it into the spinner 0x200 + i, cSC4BudgetUIWinProc's
--- TextEditKillFocus), then its accept button 0xaa4c353b (RemoveTaxesWindow keeps the rates).
local function ui_set_taxes(rate)
  local ok, why = ui_budget_sheet()
  if not ok then return nil, why end
  ok, why = ui_do("click:" .. UIR.BUDGET.taxes)
  if not ok then return nil, "taxes button: " .. tostring(why) end
  if not wait_until(function() return ui_visible(UIR.BUDGET.taxes_win) end, 5, 30) then return nil, "the taxes window did not open" end
  local text = string.format("%g", rate)
  local keys = { "end", "backspace", "backspace", "backspace", "backspace", "backspace", "backspace" }
  local c = 1
  while c <= string.len(text) do table.insert(keys, string.sub(text, c, c)) c = c + 1 end
  local i = 0
  while i <= 11 and ok do
    local e = UIR.BUDGET.taxes_win .. "/" .. string.format("0x%08x", UIR.BUDGET.tax_edit0 + i)
    ok, why = dialog_click(e)
    if ok then ok, why = key_burst(keys) end
    i = i + 1
  end
  local closed
  if ok then
    closed, why = dialog_click(UIR.BUDGET.taxes_ok)
  else
    -- Leave the modal dialog the way a player gives up: its cancel button (0xca4c352f).
    dialog_click(UIR.BUDGET.taxes_win .. "/0xca4c352f")
  end
  wait_until(function() return not ui_visible(UIR.BUDGET.taxes_win) and ui_modal_nest() == 0 end, 5, 30)
  ui_budget_close()
  if not ok then return nil, "tax field: " .. tostring(why) end
  if not closed then return nil, "taxes accept: " .. tostring(why) end
  i = 0
  while i <= 11 do
    local got = port("tax", i)
    if type(got) ~= "number" or math.abs(got - rate) > 0.05 then
      return nil, "tax " .. i .. " is " .. tostring(got) .. " after typing " .. text
    end
    i = i + 1
  end
  return true
end

function mayor_tax(rate, cause)
  mayor_log("tax", { rate }, cause)
  perform("tax", function() return ui_set_taxes(rate) end,
    function() step_taxes({ all = rate }, "mayor_tax") return 0 end)
  M.tax = rate
  pace()
end

--- A bond the way a player takes one: budget page 13 (the loan window, modal), its accept
--- button with the spinner at its starting value (SetMinMax(bond increment, ..) in
--- DisplayLoanWindow 0x1002e7226), the funds checked to rise by `n`.
local function ui_bond(n)
  local ok, why = ui_budget_sheet()
  if not ok then return nil, why end
  ok, why = ui_do("click:" .. UIR.BUDGET.loans)
  if not ok then return nil, "loans button: " .. tostring(why) end
  if not wait_until(function() return ui_visible(UIR.BUDGET.loan_win) end, 5, 30) then return nil, "the loan window did not open" end
  -- The amount (text 0x0a4c3409, what the spinner 0x8a4c34d4 shows) set with the spinner's
  -- arrows, one bond increment a click (cGZWinSpinner::GZOnMouseDownL: value +- step).
  local function amount()
    local t = sc4test.text(UIR.BUDGET.loan_amount)
    if not t then return nil end
    return tonumber((string.gsub(t, "[^%d]", "")))
  end
  local clicks = 0
  while clicks < 40 do
    local a = amount()
    if not a or a == n then break end
    sc4test.click_at(UIR.BUDGET.loan_spinner, 0.5, a < n and 0.25 or 0.75)
    ui_settle(1)
    clicks = clicks + 1
  end
  local f0 = port("funds")
  ok, why = dialog_click(UIR.BUDGET.loan_accept)
  if not ok then
    dialog_click(UIR.BUDGET.loan_close)
    ui_budget_close()
    return nil, "loan accept: " .. tostring(why)
  end
  wait_until(function() return not ui_visible(UIR.BUDGET.loan_win) and ui_modal_nest() == 0 end, 5, 30)
  ui_budget_close()
  local f1 = port("funds")
  if type(f0) ~= "number" or type(f1) ~= "number" or f1 - f0 ~= n then
    return nil, "the loan window's bond moved funds " .. tostring(f0) .. " -> " .. tostring(f1) .. ", not +" .. n
  end
  return true
end

function mayor_bond(n, cause)
  mayor_log("bond", { n }, cause)
  perform("bond", function() return ui_bond(n) end,
    function() port("bond", n) return 0 end)
  pace()
end

--- Department funding the way a player sets it: each expense row of the budget sheet
--- (0xaa3ac505..0xaa3ac50c, DoSubBudgetWindow) opens its department window (0x0423278f) with
--- the funding sliders.
local function ui_funding(f)
  local ok, why = ui_budget_sheet()
  if not ok then return nil, why end
  local k = UIR.BUDGET.first_dept
  while k <= UIR.BUDGET.last_dept do
    local row = string.format("0xaa3ac001/0x%08x", tonumber("aa3ac500", 16) + k)
    ok, why = ui_do("click:" .. row)
    if not ok then ui_budget_close() return nil, "budget row " .. row .. ": " .. tostring(why) end
    if not wait_until(function() return ui_visible(UIR.BUDGET.dept_win) end, 5, 30) then
      ui_budget_close()
      return nil, "budget row " .. row .. " opened no department window " .. UIR.BUDGET.dept_win .. " (B0326)"
    end
    ui_do("key:esc")
    k = k + 1
  end
  ui_budget_close()
  return nil, "the department windows open; their sliders are not driven yet"
end

function mayor_funding(f, cause)
  mayor_log("funding", { f }, cause)
  perform("funding", function() return ui_funding(f) end,
    function() step_funding(M.departments(), f, "mayor_funding") return 0 end)
  M.funding = f
  pace()
end
--- The department keys of the dump (`dept <key>`).
function M.departments()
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
-- The brain's actions. crates/sc4test/src/mayor/plan.rs decides (sc4test.mayor_plan); the hands
-- here carry each action out with the actuators above, check it and report it
-- (sc4test.mayor_done).

local function num(k) return snapnum(PLAY.last, k) end

--- The neighbour connection the way a player makes it, the only way there is: the PlaceNetwork
--- command never offers one (cGZToolCommandSystemSupport places with PlaceNetworkOccupants, whose
--- PlaceNetwork(build, nil, false, false) runs no AttemptNeighborConnections), while the network
--- tool's DoPlacement (0x10072251c) asks cSC4NeighborsSimulator::RequestCreateConnection
--- (0x100070e58), and its confirmation dialog (window 0x8a8dfcf5, yes 0x8a8dfd4e) answers no
--- while popups are off (nSC4UI::GenericConfirmationDialog 0x10030b655). So: popups on, the road
--- tool, the drag from the town onto the border cell, the dialog's yes, popups off again. The
--- buttons sit deeper than the dialog's own children (generic_dialog finds them with
--- GetChildAsRecursive), so they are clicked by their ids; the dialog is never left open (the
--- headless watchdog ends a modal that nothing closes): yes, else no.
local CONFIRM = { win = "0x8a8dfcf5", yes = tonumber("8a8dfd4e", 16), no = tonumber("8a8dfd4a", 16) }

local function ui_edge(kind, x1, z1, x2, z2)
  local r = UIR.NET[kind]
  if not r then return nil, kind .. ": no menu item" end
  local ok, why = ui_pick(r[1], r[2], UIR.NET_TOOL)
  if not ok then return nil, kind .. " tool: " .. tostring(why) end
  call("SetPopupModalDialogsEnabled", true)
  ok, why = ui_show_cells(x1, z1, x2, z2)
  if not ok then why = "cells off screen: " .. tostring(why) end
  local asked = false
  if ok then
    local sx, sy = ui_cell_point(x1, z1)
    sc4test.mouse(sx, sy)
    ui_settle(2)
    local a
    ok, a = sc4test.map_drag(x1, z1, x2, z2, "left", math.max(8, math.abs(x2 - x1) + math.abs(z2 - z1)))
    if not ok then why = "map_drag: " .. tostring(a) end
  end
  if ok then
    asked = wait_until(function() return ui_visible(CONFIRM.win) end, 10, 240)
    if asked then
      frames(3)
      local cok, cwhy = sc4test.click(CONFIRM.yes)
      if not cok then why = "the dialog's yes: " .. tostring(cwhy) end
      if not wait_until(function() return not ui_visible(CONFIRM.win) end, 10, 120) then
        local nok, nwhy = sc4test.click(CONFIRM.no)
        why = tostring(why) .. "; the dialog stayed open, its no: " .. tostring(nok or nwhy)
        if not wait_until(function() return not ui_visible(CONFIRM.win) end, 10, 120) then
          ui_do("key:esc")
          wait_until(function() return not ui_visible(CONFIRM.win) end, 10, 120)
        end
      end
    else
      why = "no confirmation dialog after the drag onto the border"
    end
  end
  frames(5)
  call("SetPopupModalDialogsEnabled", false)
  ui_drop_tool()
  return asked, why
end

--- The brain's `edge` action: the road onto the border and its neighbour connection. Logged as
--- `net <kind> x1 z1 x2 z2 edge`. True when a drivable connection appeared (sc4test.mayor_conns,
--- cSC4NeighborsSimulator::GetAllConnections); else the road is placed by the command so the town
--- has it, and the brain asks for the connection again later.
function mayor_edge(kind, x1, z1, x2, z2, cause)
  mayor_log("net", { kind, x1, z1, x2, z2, "edge" }, cause)
  look_at((x1 + x2) / 2, (z1 + z2) / 2, "net", math.max(math.abs(x2 - x1), math.abs(z2 - z1)))
  local c0 = port("mayor_conns") or 0
  local why = "no sc4test UI entries in this binary"
  if port_has("click_item") then
    local _
    _, why = ui_edge(kind, x1, z1, x2, z2)
  end
  local c1 = port("mayor_conns") or 0
  local made = c1 > c0
  if not made then
    uifail("edge", tostring(why))
    local bx1, bz1, bx2, bz2 = box(x1, z1, x2, z2)
    local cells = math.max(bx2 - bx1, bz2 - bz1) + 1
    if (count(NET_KINDS, bx1, bz1, bx2, bz2) or 0) < cells then cmd_net(kind, x1, z1, x2, z2) end
  elseif not M.conn_month then
    M.conn_month = M.month
  end
  mlog_line("EDGE " .. M.month .. " " .. ymd() .. " connections " .. c0 .. " -> " .. c1 .. (made and " made" or (" not made: " .. tostring(why))))
  value("act." .. M.n, made and "0" or "no-connection")
  pace()
  if made then return true end
  return false, why
end

--- Exit to the region and back into the city (logged `reenter <name>`; the fixed script replays
--- the same steps, tools/sc4mayor2script.py): SaveCity, QuitCity true, then LoadCity the way
--- play.lua's play_open_city enters a city, popup dialogs on for the settle frames after the load
--- and off again. The power and plumbing simulators run nothing until 0x6ac284f3
--- (cSC4RegionalCity::CreateSymmetricConnections 0x1003b1ab6, on the terrain's 0xca63d517 from
--- ReconcileEdgesWithNeighboringCities 0x10073f916, which returns at once with popups off, or
--- from the terrain view's second animation tick 0x10073759e); a load with popups off left the
--- headless port's reloaded city without power or water updates (the 2026-11-18 robot: power
--- 173/5999 and new water sources at 0 from its month-2 return on; scenarios/diff/water_reload.lua).
-- The advisor popup (cSC4AdvisorPopupTracker, window 0x4a9db60c) and its "Close" button (window
-- 1 in the flat rect 5 of its script, group 0x96a006b0 instance 0x4a5a89d4/0x4a5a89d5 of
-- SimCity_1.dat; DoWinProcMessage 0x1003301f2 ends the dialog on its command 678582774): with
-- popups on, queued advice comes up as a modal that nothing ends headless (the watchdog,
-- crates/gzwin/src/headless.rs, panicked on it after the robot's month-24 reload, 2026-11-18).
local ADVISOR = { win = "0x4a9db60c", close = "0x4a9db60c/0x00000005/0x00000001" }

--- Closes a modal that came up: the advisor popup by its close button, anything else (or a
--- close that did not take) by Esc.
local function close_modals()
  local k = 0
  while k < 6 and (ui_visible(ADVISOR.win) or ui_modal_nest() > 0) do
    local ok = false
    if ui_visible(ADVISOR.win) and port_has("click") then ok = sc4test.click(ADVISOR.close) end
    if not ok then ui_do("key:esc") end
    frames(3)
    k = k + 1
  end
end

--- Popups on for `n` frames after a load, as play_open_city enters a city (the load's
--- 0xca63d517 goes out only then), closing whatever modal comes up meanwhile; off again.
function popups_window(n)
  call("SetPopupModalDialogsEnabled", true)
  local i = 0
  while i < n do
    frames(1)
    if ui_visible(ADVISOR.win) or ui_modal_nest() > 0 then close_modals() end
    i = i + 1
  end
  call("SetPopupModalDialogsEnabled", false)
  frames(2)
  close_modals()
end

function mayor_reenter(cause)
  local _, name = call("GetCityName")
  if type(name) ~= "string" or name == "" then return nil, "no city name" end
  mayor_log("reenter", { name }, cause)
  call("SaveCity")
  frames(10)
  if ui_modal_nest() > 0 then close_modals() end
  if not leave_city() then return nil, "QuitCity" end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return nil, "LoadCity " .. name end
  call("SimSpeedPause")
  popups_window(settle)
  call("SimSpeedPause")
  frames(5)
  return true, name
end

--- A burning fire, located by quadrant search down to 8 cells (GetOccupantCount "Fire", both
--- binaries); nil when none burns.
local function find_fire()
  local w, h = city_size()
  local n = count("Fire", 0, 0, w - 1, h - 1) or 0
  if n == 0 then return nil end
  local x1, z1, x2, z2 = 0, 0, w - 1, h - 1
  while x2 - x1 > 8 do
    local mx, mz = math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2)
    local quads = { { x1, z1, mx, mz }, { mx + 1, z1, x2, mz }, { x1, mz + 1, mx, z2 }, { mx + 1, mz + 1, x2, z2 } }
    local found = false
    local i = 1
    while quads[i] and not found do
      local q = quads[i]
      if (count("Fire", q[1], q[2], q[3], q[4]) or 0) > 0 then
        x1, z1, x2, z2 = q[1], q[2], q[3], q[4]
        found = true
      end
      i = i + 1
    end
    if not found then break end
  end
  local fx, fz = math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2)
  mayor_log("fire_seen", { n, fx, fz }, "GetOccupantCount Fire = " .. n)
  look_at(fx, fz, "fire")
  return fx, fz
end

--- Carries out one action of the brain: true, or false and why.
local function run_action(a)
  if a.kind == "net" then
    if a.edge then return mayor_edge(a.net, a.x1, a.z1, a.x2, a.z2, a.cause) end
    local st = mayor_net(a.net, a.x1, a.z1, a.x2, a.z2, a.cause)
    return st == 0, "PlaceNetwork status " .. tostring(st)
  elseif a.kind == "zone" then
    local st = mayor_zone(a.zone, a.x1, a.z1, a.x2, a.z2, a.cause)
    return st == 0, "PlaceZone status " .. tostring(st)
  elseif a.kind == "lot" then
    local b0 = count("Building", a.x, a.z, a.x2, a.z2) or 0
    local st = mayor_lot(a.name, a.x, a.z, a.facing, a.cause)
    if st ~= 0 then return false, "PlaceLot status " .. tostring(st) end
    local b1 = count("Building", a.x, a.z, a.x2, a.z2) or 0
    if b1 <= b0 then return false, "no building on the footprint (" .. b0 .. " -> " .. b1 .. ")" end
    return true
  elseif a.kind == "tax" then
    mayor_tax(a.rate, a.cause)
    return true
  elseif a.kind == "bond" then
    mayor_bond(a.n, a.cause)
    return true
  elseif a.kind == "funding" then
    mayor_funding(a.f, a.cause)
    return true
  elseif a.kind == "reenter" then
    local ok, why = mayor_reenter(a.cause)
    return ok and true or false, why
  end
  return false, "unknown action kind " .. tostring(a.kind)
end

--- The brain's notes of its last plan, as `B <month> <note>` lines.
local function brain_notes()
  local s = port("mayor_notes")
  if type(s) ~= "string" or s == "" then return end
  for line in string.gfind(s, "[^\n]+") do mlog_line("B " .. M.month .. " " .. line) end
end

--- One month of decisions (paused): the brain's list, each action carried out and reported; when
--- one failed the brain is asked once more (it remembers the failure and picks something else).
function mayor_decide()
  if not port_has("mayor_plan") then
    if not M.blind then
      M.blind = true
      mayor_log("blind", {}, "no sc4test.mayor_plan: the brain is port-only; only the clock and the exploration run")
    end
    return
  end
  local fx, fz = find_fire()
  local round = 1
  while round <= 2 do
    local acts, why = sc4test.mayor_plan({ month = M.month, fire_x = fx, fire_z = fz })
    brain_notes()
    if type(acts) ~= "table" then
      mlog_line("BRAIN " .. M.month .. " no plan: " .. tostring(why))
      return
    end
    local failed = 0
    local i = 1
    while acts[i] do
      local a = acts[i]
      local ok, why2 = run_action(a)
      sc4test.mayor_done(a.id, ok and true or false, tostring(why2 or ""))
      if not ok then
        failed = failed + 1
        mlog_line("FAIL " .. M.month .. " #" .. a.id .. " " .. a.kind .. " " .. tostring(why2))
      end
      i = i + 1
    end
    if failed == 0 then return end
    round = round + 1
    fx, fz = nil, nil
  end
end

--- The month's numbers (sc4test.mayor_metrics) as a `K` line and a value.
function mayor_metrics(month)
  local k = port("mayor_metrics")
  if type(k) ~= "table" then return nil end
  local function pct(a, b) if b > 0 then return math.floor(100 * a / b + 0.5) end return 0 end
  local line = "pop=" .. k.pop .. " zoned=" .. k.zoned .. " powered=" .. pct(k.zoned_powered, k.zoned) .. "%"
    .. " built=" .. k.lots_developed .. " built_powered=" .. pct(k.lots_powered, k.lots_developed) .. "%"
    .. " power=" .. k.power_cons .. "/" .. k.power_prod .. " water=" .. k.water_used .. "/" .. k.water_cap
    .. " lots=" .. k.zoned_lots .. " access=" .. pct(k.lots_access_game, k.zoned_lots) .. "%"
    .. " access_known=" .. k.lots_access_known .. " frontage=" .. pct(k.lots_frontage, k.zoned_lots) .. "%"
    .. " conns=" .. k.conns .. " conn_month=" .. tostring(k.conn_month or M.conn_month)
    .. " dR=" .. math.floor(k.dR) .. " dC=" .. math.floor(k.dC) .. " dI=" .. math.floor(k.dI) .. " funds=" .. k.funds
    .. " watered=" .. pct(k.zoned_watered or 0, k.zoned) .. "%"
  mlog_line("K " .. month .. " " .. ymd() .. " " .. line)
  value("metrics.m" .. month, line)
  M.last_metrics = "month " .. month .. " " .. ymd() .. " " .. line
  return line
end

--- The minimap (sc4test.mayor_map) into the log as `A` lines, and the dump's demand, power,
--- water and plopped-lot records as `Z` lines (what the numbers behind the brain's choices
--- were); returns the map.
function mayor_map(month)
  local s = port("mayor_map")
  if type(s) ~= "string" then return nil end
  mlog_line("A " .. month .. " " .. ymd())
  for row in string.gfind(s, "[^\n]+") do mlog_line("A " .. row) end
  local ok, path = port("dump")
  local f = ok and type(path) == "string" and io.open(path, "r")
  if f then
    for line in f:lines() do
      if string.find(line, "^demand ") or string.find(line, "^sim p") or (string.find(line, "^lot ") and (string.find(line, "zone=15 ") or string.find(line, "zone=0 "))) then
        mlog_line("Z " .. month .. " " .. line)
      end
    end
    f:close()
  end
  return s
end

-- The lots the brain plops, by PLAY.LOTS role (their catalog names and sizes go to the brain).
local BRAIN_LOTS = { "coal", "gas", "pump", "tower", "fire", "police", "clinic", "school", "hospital",
  "park_small", "playground", "park" }

--- A site the brain picks for an exploration action (sc4test.mayor_site: strip, free, frontage,
--- building, road): x1, z1, x2, z2, facing, or nil.
local function site(kind, w, d)
  local x1, z1, x2, z2, f = port("mayor_site", kind, w or 1, d or 1)
  if type(x1) ~= "number" then return nil end
  return x1, z1, x2, z2, f
end

-- ----------------------------------------------------------------------------------------------
-- Exploration: everything a player can do, once in a while. Not needed to run the city; small or
-- reversible where possible. Every `explore_every:<n>` months (default 2) the next one or two
-- entries of a seed-shuffled order of EXPLORE run (the order cycles, so a long run does every
-- one). Each attempt is logged (`X <id> <ran|fail> <detail>` in the mayor log and `value
-- explore.<n>`); the replayable parts go through the same logged actions as the rules (net, lot,
-- tax, ..., `cmd <Command> args` for any other sc4app command, `port <entry> args` for the
-- port-only actuators). At the end, `coverage.<id>` says ran / failed / never.
--
-- The table: { id, how } and the function. `how` is the path tried: ui (input:ui, through
-- sc4test.click/map_*), cmd (an sc4app command; the fixed script replays it), port (an sc4test
-- actuator; the fixed script keeps it as a comment), none (no entry in either: always a fail,
-- the reason says why).

--- Logs and runs an sc4app command (replayed as is by the fixed script).
local function xcmd(name, args, cause)
  local a = args or {}
  mayor_log("cmd", { name, unpack(a) }, cause)
  local st = call(name, unpack(a))
  value("act." .. M.n, tostring(st))
  return st
end

--- Logs and runs a port-only actuator.
local function xport(name, args, cause)
  local a = args or {}
  mayor_log("port", { name, unpack(a) }, cause)
  if not port_has(name) then return nil, "no sc4test." .. name end
  return port(name, unpack(a))
end

--- Pause again after something that may have unpaused (the speed commands set and run).
--- Frames that matter to the replay (logged as `wait <n>`; the fixed script waits the same).
local function xframes(n)
  mayor_log("wait", { n }, "explore")
  frames(n)
end

local function repause()
  xcmd("SimSpeedFast", {}, "explore: back to paused")
  xframes(2)
  xcmd("SimSpeedPause", {}, "explore: back to paused")
end

--- Buildings in a box (GetOccupantCount, both binaries).
local function buildings(x1, z1, x2, z2)
  return count("Building", x1, z1, x2, z2) or 0
end

-- The exploration strip: a 6x6 piece of free land the brain keeps out of its plan
-- (sc4test.mayor_site "strip"); a corner of the map without the brain.
local function strip()
  if not M.strip then
    local x1, z1, x2, z2 = site("strip")
    if x1 then M.strip = { x1, z1, x2, z2 } else M.strip = { 2, 2, 7, 7 } end
  end
  return M.strip[1], M.strip[2], M.strip[3], M.strip[4]
end

--- A panel the way a player looks at it: the route's clicks, then `inner` (a button of the
--- panel, or nil), a look, and the route's last button again (it toggles the panel closed).
--- `shows` is the window that must be on screen after the clicks.
local function panel_open(route, inner, shows, what)
  if M.input ~= "ui" or not port_has("click_item") then return nil, what .. ": UI only (input:ui), no command opens it" end
  local ok, why = ui_route_open(route)
  if ok and inner then
    local d
    ok, d = ui_do("click:" .. inner)
    if not ok then why = "click " .. inner .. ": " .. tostring(d) end
  end
  if ok and shows and not wait_until(function() return ui_visible(shows) end, 5, 30) then
    ok, why = nil, shows .. " not on screen after the clicks"
  end
  frames(15)
  if ui_visible(route[table.getn(route)]) then ui_do("click:" .. route[table.getn(route)]) end
  ui_do("key:esc")
  if not ok then uifail(what, why) return nil, what .. ": " .. why end
  return true, what .. " via " .. table.concat(route, " > ") .. (inner and (" > " .. inner) or "")
end

-- The info panel's map views panel (PANEL_498 0x99887755, ShowMayorSubPanel) and its view
-- buttons 0x8a2871d6/0x5001..0x5011.
local function data_view(k)
  local b = 20481 + math.mod(k, 17) -- 0x5001
  return panel_open({ UIR.TAB.mayor, "0xe9889775/0x99887755" }, string.format("0x8a2871d6/0x%08x", b), "0x8a2871d6", "dataviews")
end

local function ordinance_ids(n)
  local out = {}
  local i = 1
  while SC4ORDINANCES and SC4ORDINANCES[i] and table.getn(out) < n do
    local id = tonumber(SC4ORDINANCES[i][2], 16)
    if port("ordinance", id) == 1 then table.insert(out, id) end
    i = i + 1
  end
  return out
end

local function flora_in(x1, z1, x2, z2) return count("Flora", x1, z1, x2, z2) or 0 end

local function plant(x1, z1, x2, z2, what)
  local n0 = flora_in(x1, z1, x2, z2)
  if x1 == x2 and z1 == z2 and n0 > 0 then
    -- A tree already stands there (a reloaded save): one more click plants nothing new.
    mlog_line("SEEN " .. what .. " a tree already on " .. x1 .. "," .. z1)
    return true, "flora " .. n0 .. " already"
  end
  local done = false
  if M.input == "ui" and port_has("click_item") then
    -- Landscape menu, the trees catalog, its first tree (Maple 0x16600000).
    local ok, why = ui_pick("trees", "16600000", UIR.FLORA_TOOL)
    if ok then
      if x1 == x2 and z1 == z2 then ok, why = ui_cell_click(x1, z1) else ok, why = ui_drag(x1, z1, x2, z2) end
    end
    ui_drop_tool()
    done = flora_in(x1, z1, x2, z2) > n0
    if not done then uifail(what, ok and "the flora tool planted nothing" or tostring(why)) end
  end
  if not done then xport("plant", { x1, z1, x2, z2 }, what .. " (no flora tool from the UI)") end
  local n1 = flora_in(x1, z1, x2, z2)
  if n1 > n0 then return true, "flora " .. n0 .. " -> " .. n1 end
  return nil, "no Flora occupant appeared (" .. n0 .. " -> " .. n1 .. ")"
end

--- A mayor-mode brush (UIR.MENU raise/lower/level) dragged over two cells of the strip; the
--- altitude of the first cell must move the brush's way (level: any change or none).
local function terraform(menu, what)
  if M.input ~= "ui" or not port_has("click_item") then return nil, what .. ": no command (terrain tools are UI only)" end
  local x1, z1 = strip()
  local a0 = port("altitude", x1 + 1, z1 + 1)
  local ok, why = ui_tool_button(menu, UIR.TERRAIN_TOOL)
  if not ok then uifail("terrain_" .. what, why) return nil, why end
  ok, why = ui_drag(x1 + 1, z1 + 1, x1 + 2, z1 + 2)
  ui_drop_tool()
  if not ok then uifail("terrain_" .. what, why) return nil, why end
  local a1 = port("altitude", x1 + 1, z1 + 1)
  local d = what .. ": altitude " .. tostring(a0) .. " -> " .. tostring(a1)
  if type(a0) == "number" and type(a1) == "number" then
    if (what == "raise" and a1 <= a0) or (what == "lower" and a1 >= a0) then
      uifail("terrain_" .. what, "the brush drag left the altitude " .. a0 .. " -> " .. a1)
      return nil, d
    end
  end
  return true, d
end

local function fire_at()
  local w, h = city_size()
  if (count("Fire", 0, 0, w - 1, h - 1) or 0) == 0 then return nil end
  local x1, z1, x2, z2 = strip()
  return x1 + 2, z1 + 2
end


-- Tree emojis: pixel art planted cell by cell ('#' = a tree), shape and place from the seed.
EMOJIS = {
  smiley = { "..#####..", ".#.....#.", "#..#.#..#", "#.......#", "#.#...#.#", "#..###..#", ".#.....#.", "..#####.." },
  heart = { ".##...##.", "####.####", "#########", "#########", ".#######.", "..#####..", "...###...", "....#...." },
  star = { "....#....", "....#....", "...###...", "#########", ".#######.", "..#####..", ".###.###.", ".##...##.", "#.......#" },
  tree = { "...#...", "..###..", ".#####.", "#######", "..###..", ".#####.", "#######", "...#...", "...#..." },
  thumbs = { "...##...", "...##...", "..###...", "########", "########", "#######.", "#######.", "######.." },
}
local EMOJI_ORDER = { "smiley", "heart", "star", "tree", "thumbs" }

--- The free land of the emoji: a piece of land out of the brain's plan (sc4test.mayor_site
--- "free"), the seed moving it along when there is room.
local function emoji_site(rows, cols)
  local x1, z1 = site("free", cols + 2 * math.mod(M.eseed or M.seed, 3), rows)
  if not x1 then return nil end
  M.eseed = lcg(M.eseed or (M.seed + 7))
  return x1 + math.mod(M.eseed, 3), z1
end

local function flora_emoji()
  M.eseed = lcg(M.eseed or (M.seed + 7))
  local name = EMOJI_ORDER[math.mod(M.eseed, table.getn(EMOJI_ORDER)) + 1]
  local bmp = EMOJIS[name]
  local rows, cols = table.getn(bmp), string.len(bmp[1])
  local x0, z0 = emoji_site(rows, cols)
  if not x0 then return nil, "no free land for a " .. cols .. "x" .. rows .. " emoji" end
  mayor_log("emoji", { name, x0, z0 }, "explore: a tree emoji")
  look_at(x0 + cols / 2, z0 + rows / 2, "emoji")
  local ui = M.input == "ui" and port_has("click_item") and ui_pick("trees", "16600000", UIR.FLORA_TOOL)
  if ui then ui_show_cells(x0, z0, x0 + cols - 1, z0 + rows - 1) end
  local want, hit, extra = 0, 0, 0
  local before = {}
  local rr = 1
  while rr <= rows do
    local cc = 1
    while cc <= cols do
      before[rr * 100 + cc] = flora_in(x0 + cc - 1, z0 + rr - 1, x0 + cc - 1, z0 + rr - 1)
      cc = cc + 1
    end
    rr = rr + 1
  end
  local r = 1
  while r <= rows do
    local c = 1
    while c <= cols do
      local x, z = x0 + c - 1, z0 + r - 1
      if string.sub(bmp[r], c, c) == "#" then
        want = want + 1
        if ui then
          sc4test.map_click(x, z, "left")
          ui_settle(1)
        end
        if flora_in(x, z, x, z) == 0 then port("plant", x, z) end
        if flora_in(x, z, x, z) > 0 then hit = hit + 1 end
      elseif flora_in(x, z, x, z) > before[r * 100 + c] then
        extra = extra + 1
      end
      c = c + 1
    end
    r = r + 1
  end
  if ui then ui_do("key:esc") end
  -- The camera on it, for watch mode (SetViewTarget "cell" x z, 0x1007078c3).
  xcmd("SetViewTarget", { "cell", x0 + math.floor(cols / 2), z0 + math.floor(rows / 2) }, "explore: the camera on the emoji")
  local d = name .. " at " .. x0 .. "," .. z0 .. ": " .. hit .. "/" .. want .. " cells with trees, " .. extra .. " new trees outside the shape"
  value("emoji." .. M.month, d)
  if hit == 0 then return nil, d end
  return hit == want and extra == 0, d
end

EXPLORE = {
  { "tax_raise", "cmd/port", function() mayor_tax(M.tax + 1, "explore: raise every tax") return true end },
  { "tax_lower", "cmd/port", function() mayor_tax(M.tax - 1, "explore: lower every tax") return true end },
  { "tax_class", "port", function()
    local r = (port("tax", 0) or M.tax) + 1
    xport("set_tax", { 0, r }, "explore: R$ tax only")
    return true, "R$ " .. r
  end },
  { "funding_down", "port", function()
    local d = M.departments()
    if not d[1] then return nil, "no department in the dump" end
    M.xdept = d[math.mod(M.seed, table.getn(d)) + 1]
    xport("set_funding", { M.xdept, 0.8 }, "explore: one department to 80%")
    return true, string.format("%08x", M.xdept)
  end },
  { "funding_up", "port", function()
    local d = M.xdept or M.departments()[1]
    if not d then return nil, "no department in the dump" end
    xport("set_funding", { d, 1.1 }, "explore: one department to 110%")
    return true, string.format("%08x", d)
  end },
  { "ordinances_on", "port", function()
    local ids = ordinance_ids(3)
    if not ids[1] then return nil, "no ordinance available yet" end
    local i = 1
    while ids[i] do xport("set_ordinance", { ids[i], true }, "explore: ordinance on") i = i + 1 end
    M.xords = ids
    return true, table.getn(ids) .. " on"
  end },
  { "ordinances_off", "port", function()
    local ids = M.xords or ordinance_ids(3)
    if not ids[1] then return nil, "no ordinance available yet" end
    local i = 1
    while ids[i] do xport("set_ordinance", { ids[i], false }, "explore: ordinance off") i = i + 1 end
    return true, table.getn(ids) .. " off"
  end },
  -- 15000: the loan window's spinner starts at the bond increment (5000, DisplayLoanWindow
  -- 0x1002e7226) and steps 10000 (its UI resource), so a player can take 5000 + 10000k.
  { "bond_take", "port", function() mayor_bond(15000, "explore: take a bond") return true end },
  { "bond_repay", "none", function()
    return nil, "no entry: cISC4BudgetSimulator has no repay (the budget window's loan list only), no command"
  end },
  { "mysim_open", "ui/cmd", function()
    if M.input == "ui" and port_has("click_item") and ui_do("click:" .. UIR.TAB.mysim) then
      frames(15)
      ui_do("key:esc")
      return true, "MySim tab of the main panel"
    end
    xcmd("ToggleMySimPanel", {}, "explore: MySim panel")
    frames(10)
    xcmd("ToggleMySimPanel", {}, "explore: MySim panel closed")
    return true, "ToggleMySimPanel"
  end },
  { "mysim_add", "ui", function()
    if not argval("explore_risky") then return nil, "skipped: the pick dialog panics (U3, pick_sim_win_proc.rs:362); pass explore_risky" end
    if M.input ~= "ui" or not port_has("click") then return nil, "UI only (input:ui)" end
    local ok, d = ui_do("click:" .. UIR.TAB.mysim)
    if not ok then return nil, "MySim tab: " .. tostring(d) end
    ok, d = ui_do("click:0xca1f1d9c/0x8a8f410c")
    frames(10)
    ui_do("key:esc")
    ui_do("key:esc")
    if not ok then return nil, "add a Sim: " .. tostring(d) end
    return true, "pick dialog"
  end },
  { "offers", "none", function()
    return nil, "no command answers advisor/reward/neighbour offers; with popups off the game resolves them itself"
  end },
  { "park_plop", "cmd", function()
    local x1, z1 = strip()
    local st = mayor_lot(PLAY.LOTS.park_small, x1, z1, 0, "explore: a small park to demolish later")
    M.xpark = (st == 0)
    return st == 0, "PlaceLot " .. tostring(st)
  end },
  { "demolish_small", "cmd", function()
    local x1, z1 = strip()
    local n0 = buildings(x1, z1, x1, z1)
    local st = xcmd("Demolish", { x1, z1, x1, z1, "None" }, "explore: demolish one cell of the strip")
    frames(2)
    return st == 0, "Demolish " .. tostring(st) .. ", buildings " .. n0 .. " -> " .. buildings(x1, z1, x1, z1)
  end },
  { "terrain_raise", "ui", function() return terraform("raise", "raise") end },
  { "terrain_lower", "ui", function() return terraform("lower", "lower") end },
  { "terrain_level", "ui", function() return terraform("level", "level") end },
  { "terrain_smooth", "none", function()
    -- The founded city's landscape menu (0x49923239) has raise, lower, level, trees and signs;
    -- the god panel's terraform menu (0x8a32dddb, smooth among its brushes) is gone once the
    -- city is established (the god tab then shows 0x0a78827a: disasters and edge tools only).
    return nil, "no smooth brush in a founded city (landscape menu 0x49923239)"
  end },
  { "disaster_fire", "port", function()
    local x1, z1 = strip()
    -- On a building (a developed lot the brain names): a fire needs something flammable.
    local bx, bz = site("building")
    if not bx then return nil, "no developed lot yet" end
    local ok, why = xport("disaster", { tonumber("621cda33", 16), bx, bz }, "explore: a fire on a building")
    if ok == nil then return nil, tostring(why) end
    return ok, "AttemptDisasterStart " .. tostring(ok)
  end },
  { "disaster_tornado", "port", function()
    local x1, z1 = strip()
    local ok, why = xport("disaster", { tonumber("6a7b4397", 16), x1 + 3, z1 + 3 }, "explore: an effect disaster (tornado)")
    if ok == nil then return nil, tostring(why) end
    return ok, "AttemptDisasterStart " .. tostring(ok)
  end },
  { "dispatch_fire", "cmd+map", function()
    local x, z = fire_at()
    if not x then x, z = strip() end
    xcmd("DispatchFireTool", {}, "explore: dispatch fire fighters")
    frames(2)
    local tool = port("tool")
    if port_has("map_click") then sc4test.map_click(x, z, "left") ui_settle(5) end
    xcmd("Cancel", {}, "explore: end dispatch")
    if tool ~= "cSC4ViewInputControlDispatch" then return nil, "DispatchFireTool gave tool " .. tostring(tool) end
    return true, "at " .. x .. "," .. z
  end },
  { "dispatch_police", "cmd+map", function()
    local x, z = strip()
    xcmd("DispatchPoliceTool", {}, "explore: dispatch police")
    frames(2)
    local tool = port("tool")
    if port_has("map_click") then sc4test.map_click(x, z, "left") ui_settle(5) end
    xcmd("Cancel", {}, "explore: end dispatch")
    if tool ~= "cSC4ViewInputControlDispatch" then return nil, "DispatchPoliceTool gave tool " .. tostring(tool) end
    return true, "at " .. x .. "," .. z
  end },
  { "transit_bus", "cmd", function()
    local l = lot_named("Utils12x4_BusStation")
    if not l then return nil, "no bus station in the catalog" end
    local x1, z1, _, _, f = site("frontage", l.w, l.d)
    if not x1 then return nil, "no site with frontage" end
    local st = mayor_lot("Utils12x4_BusStation", x1, z1, f, "explore: a bus stop by a connected road")
    return st == 0, "PlaceLot " .. tostring(st)
  end },
  { "transit_rail", "cmd", function()
    local x1, z1, x2 = strip()
    local st = mayor_net("Rail", x1, z1 + 4, x2, z1 + 4, "explore: a short rail line in the strip")
    return st == 0, "PlaceNetwork " .. tostring(st)
  end },
  { "transit_subway", "cmd", function()
    local x1, z1, x2, z2 = site("road", 12)
    if not x1 then return nil, "no straight road built yet" end
    local st = mayor_net("Subway", x1, z1, x2, z2, "explore: subway under the trunk")
    local sx, sz, _, _, f = site("frontage", 1, 1)
    local st2 = "no site"
    if sx then st2 = mayor_lot("Utils1x1_SubwayStation", sx, sz, f, "explore: a subway station") end
    return st == 0, "PlaceNetwork " .. tostring(st) .. ", station " .. tostring(st2)
  end },
  { "reward_plop", "none", function()
    return nil, "no reward lot in the catalog (tools/sc4lotcat.py lists CV/U/PZ ploppables only)"
  end },
  { "query", "cmd+map", function()
    local qx, qz = site("building")
    if not qx then qx, qz = strip() end
    xcmd("QueryTool", {}, "explore: query a lot")
    frames(2)
    local tool = port("tool")
    if port_has("map_click") then sc4test.map_click(qx, qz, "left") ui_settle(10) ui_do("key:esc") end
    xcmd("Cancel", {}, "explore: end query")
    if tool ~= "cSC4ViewInputControlQuery" then return nil, "QueryTool gave tool " .. tostring(tool) end
    return true, "query"
  end },
  { "dataviews", "ui", function() M.dv = (M.dv or M.seed) + 1 return data_view(M.dv) end },
  -- The advisors panel (PANEL_ADVISORS 0x49edf9b7) and its first advisor button.
  { "advisors", "ui", function() return panel_open({ UIR.TAB.mayor, "0xe9889775/0x49edf9b7" }, "0x6a15c767/0xca15c7cf", "0x6a15c767", "advisors") end },
  -- The main panel's news button (0x44) shows the ticker 0x43.
  { "news", "ui", function() return panel_open(UIR.MENU.news, nil, "0x00000043", "news") end },
  { "panels", "cmd", function()
    local names = { "ToggleMayorPanel", "ToggleGodPanel", "ToggleOptionsPanel" }
    local i = 1
    while names[i] do
      xcmd(names[i], {}, "explore: open a panel")
      frames(5)
      xcmd(names[i], {}, "explore: close it")
      i = i + 1
    end
    return true, "mayor, god, options"
  end },
  { "camera_zoom", "cmd", function()
    M.cam_level = nil -- the watch camera's level is no longer known
    xcmd("ZoomIn", {}, "explore: zoom in")
    frames(5)
    xcmd("ZoomOut", {}, "explore: zoom out")
    return true, "in, out"
  end },
  { "camera_rotate", "cmd", function()
    xcmd("RotateCW", {}, "explore: rotate")
    frames(5)
    xcmd("RotateCCW", {}, "explore: rotate back")
    return true, "cw, ccw"
  end },
  { "speed", "cmd", function()
    xcmd("SimSpeedSlow", {}, "explore: turtle")
    xframes(20)
    xcmd("SimSpeedMedium", {}, "explore: llama")
    xframes(20)
    xcmd("SimSpeedFast", {}, "explore: cheetah")
    xframes(20)
    xcmd("SimSpeedPause", {}, "explore: pause")
    xframes(5)
    xcmd("SimSpeedPause", {}, "explore: unpause")
    xframes(5)
    repause()
    return true, "slow medium fast pause unpause"
  end },
  { "save_city", "cmd", function()
    local st = xcmd("SaveCity", {}, "explore: save")
    frames(10)
    return st == 0, "SaveCity " .. tostring(st)
  end },
  { "exit_return", "cmd", function() return mayor_reenter("explore: exit to the region and come back") end },
  { "trees_single", "ui/port", function()
    local x1, z1 = strip()
    return plant(x1 + 5, z1, x1 + 5, z1, "trees_single")
  end },
  { "flora_emoji", "ui/port", flora_emoji },
  { "trees_patch", "ui/port", function()
    local x1, z1 = strip()
    return plant(x1 + 3, z1 + 1, x1 + 5, z1 + 3, "trees_patch")
  end },
}

local function shuffle_order()
  local n = table.getn(EXPLORE)
  local o = {}
  local i = 1
  while i <= n do o[i] = i i = i + 1 end
  local s = M.seed
  i = n
  while i > 1 do
    s = lcg(s)
    local j = math.mod(s, i) + 1
    o[i], o[j] = o[j], o[i]
    i = i - 1
  end
  return o
end

--- One or two exploration actions when the month is due.
function mayor_explore()
  local every = argnum("explore_every", 2)
  if every <= 0 or math.mod(M.month, every) ~= 0 or M.month == 0 then return end
  M.xorder = M.xorder or shuffle_order()
  M.xnext = M.xnext or 1
  M.xseed = lcg(M.xseed or M.seed)
  local k = 1 + math.mod(M.xseed, 2)
  while k > 0 do
    local e = EXPLORE[M.xorder[M.xnext]]
    M.xnext = math.mod(M.xnext, table.getn(EXPLORE)) + 1
    local okc, ok, detail = true, nil, nil
    ok, detail = e[3]()
    local c = M.cov[e[1]] or { ran = 0, fail = 0 }
    if ok then c.ran = c.ran + 1 else c.fail = c.fail + 1 end
    c.last = tostring(detail)
    M.cov[e[1]] = c
    local line = "X " .. M.month .. " " .. e[1] .. " " .. (ok and "ran" or "fail") .. " " .. tostring(detail)
    mlog_line(line)
    value("explore." .. M.month .. "." .. e[1], (ok and "ran " or "fail ") .. tostring(detail))
    k = k - 1
  end
  call("Cancel")
  frames(2)
end

--- The coverage table: one value per EXPLORE entry (ran / failed / never), also in the log.
function mayor_coverage()
  local i = 1
  local nr, nf, nn = 0, 0, 0
  while EXPLORE[i] do
    local id, how = EXPLORE[i][1], EXPLORE[i][2]
    local c = M.cov[id]
    local v
    if not c then
      v = "never (" .. how .. ")"
      nn = nn + 1
    elseif c.ran > 0 then
      v = "ran x" .. c.ran .. (c.fail > 0 and (" fail x" .. c.fail) or "") .. " (" .. how .. ") " .. c.last
      nr = nr + 1
    else
      v = "failed x" .. c.fail .. " (" .. how .. ") " .. c.last
      nf = nf + 1
    end
    value("coverage." .. id, v)
    mlog_line("C " .. id .. " " .. v)
    i = i + 1
  end
  -- The watch camera's levels (zoom:auto / zoom:<n>): coverage of the renderer at each.
  local zk = { "camera_zoom_0", "camera_zoom_1", "camera_zoom_2", "camera_zoom_3", "camera_zoom_4", "camera_zoom_5", "camera_rotate_auto" }
  local k = 1
  while zk[k] do
    local c = M.cov[zk[k]]
    if c then
      local v = "ran x" .. c.ran .. (c.fail > 0 and (" fail x" .. c.fail) or "") .. " (watch camera) " .. c.last
      value("coverage." .. zk[k], v)
      mlog_line("C " .. zk[k] .. " " .. v)
    end
    k = k + 1
  end
  value("coverage", "ran " .. nr .. " failed " .. nf .. " never " .. nn .. " of " .. table.getn(EXPLORE))
  return nn
end

-- ----------------------------------------------------------------------------------------------
-- The run.

local function wall()
  local w = port("wall")
  if type(w) == "number" then return w end
  return os.time()
end

--- Founds the robot's state on the open city and gives the brain its seed, the lots it may plop
--- (PLAY.LOTS roles with the catalog's names and sizes) and, for a founded city, the work area
--- (`opts.area`, the cleared box).
function mayor_begin(opts)
  local w, h = city_size()
  M.n, M.month, M.uifails, M.cov, M.am_peak = 0, 0, {}, {}, 0
  M.seed = opts.seed or 1
  M.tax, M.funding, M.strip, M.conn_month, M.blind, M.lastb = 9, nil, nil, nil, nil, {}
  M.input = argval("input", "cmd")
  local zv = argval("zoom")
  if zv == "auto" then
    M.zoom = "auto"
  elseif tonumber(zv or "") then
    M.zoom = math.max(0, math.min(5, math.floor(tonumber(zv))))
  else
    M.zoom = nil
  end
  local lp = argval("mlog", SC4L.result_path .. ".mayor.log")
  M.log_path = lp
  M.logf = io.open(lp, "w")
  value("mlog", lp)
  mlog_line("# mayor seed=" .. M.seed .. " size=" .. w .. "x" .. h .. " input=" .. M.input .. " base=" .. (opts.base or "-"))
  if opts.clear then
    local c = opts.clear
    mayor_log("demolish", { c[1], c[2], c[3], c[4] }, "clear the robot's box in a founded city")
    call("Demolish", c[1], c[2], c[3], c[4], "None")
    frames(2)
  end
  if port_has("mayor_begin") then
    local lots = {}
    local i = 1
    while BRAIN_LOTS[i] do
      local l = lot_named(PLAY.LOTS[BRAIN_LOTS[i]])
      if l then table.insert(lots, { role = BRAIN_LOTS[i], name = l.name, w = l.w, d = l.d }) end
      i = i + 1
    end
    local b = { seed = M.seed, lots = lots }
    if opts.area then b.x1, b.z1, b.x2, b.z2 = opts.area[1], opts.area[2], opts.area[3], opts.area[4] end
    sc4test.mayor_begin(b)
  end
  look_at(w / 2, h / 2, "overview")
end

--- The sim state of the dump (`sim simulator speed= paused= any_paused=`), for a stall report.
local function sim_state()
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return "no dump" end
  local f = io.open(path, "r")
  if not f then return "dump unreadable" end
  local r = "no sim record"
  for line in f:lines() do
    if string.find(line, "^sim simulator") then r = line end
  end
  f:close()
  return r
end

--- advance_month with a stall watch: a month that does not come within `stall_frames:` frames
--- (default 3000) is logged (`STALL <month> <date> <sim state> modal=<n>`), the game is resumed
--- the way a player would (Cancel, SimSpeedPause twice: the toggle, then the speed again) and
--- waited for once more. false when it is still stuck (the case fails: a finding).
function mayor_advance(month)
  local saved = SC4L.args.month_frames
  SC4L.args.month_frames = tostring(argnum("stall_frames", 3000))
  local ok = advance_month()
  if not ok then
    mlog_line("STALL " .. month .. " " .. ymd() .. " " .. sim_state() .. " modal=" .. tostring(ui_modal_nest()))
    value("stall.m" .. month, sim_state())
    call("Cancel")
    call("SimSpeedPause")
    frames(2)
    call("SimSpeedPause")
    ok = advance_month()
    mlog_line("STALL " .. month .. " after resume: " .. (ok and "moved" or "still stuck") .. " " .. sim_state())
  end
  SC4L.args.month_frames = saved
  return ok
end

--- A screenshot of the town (sc4test.shot, after the next frame): the camera over the brain's
--- districts at zoom 1, the file name logged (`SHOT <month> <file>`).
function shot_town(month)
  local ds = port("mayor_districts")
  local x1, z1, x2, z2 = nil, nil, nil, nil
  local i = 1
  while type(ds) == "table" and ds[i] do
    local d = ds[i]
    x1 = math.min(x1 or d.x1, d.x1)
    z1 = math.min(z1 or d.z1, d.z1)
    x2 = math.max(x2 or d.x2, d.x2)
    z2 = math.max(z2 or d.z2, d.z2)
    i = i + 1
  end
  if x1 then
    call("SetViewTarget", "cell", math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2))
    call("Zoom1")
    M.cam_level = 1
  end
  frames(20)
  local ok, file = port("shot", "mayor-m" .. month)
  frames(3)
  mlog_line("SHOT " .. month .. " " .. tostring(file))
  value("shot.m" .. month, tostring(file))
end

--- Plays until `opts.seconds` of wall clock or `opts.max_months` game months, checking the
--- invariants along the way. Returns the months played.
function mayor_play(opts)
  local t0 = wall()
  local seconds = opts.seconds or 60
  local max_months = opts.max_months or 100000
  local save_every = opts.save_every or 24
  local rss0, rss_peak = nil, 0
  local d0 = port("draws")
  PLAY.speed = argval("speed", opts.speed or "fast")
  PLAY.snaps = {}
  local map_every = argnum("map_every", 12)
  local shots = {}
  for m in string.gfind(argval("shots", ""), "%d+") do shots[tonumber(m)] = true end
  snapshot("m0")
  mayor_decide()
  mayor_metrics(0)
  mayor_map(0)
  local month = 0
  while month < max_months and wall() - t0 < seconds do
    if not mayor_advance(month) then
      fail_at(1, "the date did not move in month " .. month .. " (STALL lines in the mayor log)")
      break
    end
    month = month + 1
    M.month = month
    -- One snapshot block a month, not kept (a 60-minute run makes thousands).
    PLAY.snaps = {}
    local s = snapshot("m" .. month)
    local rss = port("rss")
    if rss then
      if month == 3 then rss0 = rss end
      if rss > rss_peak then rss_peak = rss end
      value("rss.m" .. month, rss)
    end
    local dr = port("draws")
    if dr then value("draws.m" .. month, dr) end
    value("vehicles.m" .. month, count("Vehicle") or "nil")
    value("automata.m" .. month, count("Automaton") or "nil")
    local av, ap, aa = port("automata")
    if av then
      value("am.m" .. month, av .. " " .. ap .. " " .. aa)
      if av + ap + aa > M.am_peak then M.am_peak = av + ap + aa end
    end
    local dn = 0
    if type(dr) == "number" then dn = dr end
    mlog_line("M " .. month .. " " .. ymd() .. " pop=" .. num("pop") .. " funds=" .. num("funds") .. " rss=" .. tostring(rss)
      .. " draws=" .. dn .. " vehicles=" .. tostring(count("Vehicle")) .. " automata=" .. tostring(count("Automaton"))
      .. " am=" .. table.concat({ port("automata") }, "/")
      .. " fires=" .. tostring(count("Fire")) .. " wall=" .. math.floor(wall() - t0))
    if M.zoom then
      -- The camera on the district that grew (its buildings, GetOccupantCount).
      local ds = port("mayor_districts")
      local i = 1
      while type(ds) == "table" and ds[i] do
        local d = ds[i]
        local b = buildings(d.x1, d.z1, d.x2, d.z2)
        if b > (M.lastb[d.name] or 0) then
          M.lastb[d.name] = b
          look_at((d.x1 + d.x2) / 2, (d.z1 + d.z2) / 2, "grow")
          break
        end
        i = i + 1
      end
    end
    mayor_decide()
    mayor_metrics(month)
    if map_every > 0 and math.mod(month, map_every) == 0 then mayor_map(month) end
    if shots[month] then shot_town(month) end
    mayor_explore()
    if save_every > 0 and math.mod(month, save_every) == 0 and port_has("save_reload_same") then
      mayor_log("savecheck", {}, "every " .. save_every .. " months")
      expect_save_reload_same()
      call("SimSpeedPause")
      -- The reloaded city's power and plumbing simulators run nothing until 0x6ac284f3, which
      -- the load sends with popups on only (mayor_reenter; scenarios/diff/reload_sims.lua):
      -- popups on for the settle frames, as play_open_city enters a city.
      popups_window(SC4L.settle_frames)
      call("SimSpeedPause")
      if not port("funds") then fail_at(1, "no city after the save/reload round trip") break end
    end
  end
  value("months", month)
  mayor_metrics(month)
  if string.find(argval("shots", ""), "end", 1, true) then shot_town(month) end
  local amap = mayor_map(month)
  if amap then
    local ap = argval("ascii", (M.log_path or (SC4L.result_path .. ".mayor.log")) .. ".ascii")
    local f = io.open(ap, "w")
    if f then
      f:write("# mayor seed=" .. M.seed .. " " .. tostring(M.last_metrics) .. "\n" .. amap)
      f:close()
      value("ascii", ap)
    end
  end
  mlog_line("S months=" .. month .. " wall=" .. math.floor(wall() - t0) .. " decisions=" .. M.n .. " rss0=" .. tostring(rss0)
    .. " rss_peak=" .. rss_peak .. " draws=" .. tostring(port("draws")) .. " automata_peak=" .. M.am_peak)
  value("wall_seconds", wall() - t0)
  value("decisions", M.n)
  value("rss.peak", rss_peak)
  if rss0 then
    local grow = rss_peak - rss0
    value("rss.growth", grow)
    local limit = opts.rss_growth_mb or argnum("rss_growth_mb", 1024)
    expect(grow <= limit, "RSS grew " .. grow .. " MB after month 3 (limit " .. limit .. " MB)")
  end
  if d0 then
    local d1 = port("draws")
    value("draws.total", tostring(d1 - d0))
    expect(d1 > d0, "no draw reached the null sink while the city ran (the 3D path did not run)")
  end
  if opts.min_months then
    expect(month >= opts.min_months, "reached month " .. month .. ", target " .. opts.min_months)
  end
  local never = mayor_coverage()
  if opts.explore_all then expect(never == 0, never .. " exploration actions never came up") end
  local n = 0
  for k, c in pairs(M.uifails) do
    value("uifail_kind." .. n, k .. " x" .. c)
    n = n + 1
  end
  if M.logf then M.logf:close() M.logf = nil end
  return month
end
