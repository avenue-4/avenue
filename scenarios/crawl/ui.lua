-- scenarios/crawl/ui.lua: the UI crawler's cases (.tasks/drafts/ui-crawler.md). A family whose
-- cases come from a file, generated breadth-first over UI states by tools/sc4crawl.py:
--   paths:<file>   one case per line: <name> TAB <base> TAB <action> <action> ...
--   out:<dir>      the traces: <dir>/<name>.trace
-- A case opens its base (scenarios/lua/ui.lua ui_base), then runs its actions, writing after the
-- load and after each action one record (flushed: a crash keeps the prefix):
--   action <i> <action> -> <ok|nil> <detail>
--   <the sc4test.ui_tree() block>
-- and `end ok` at the end (`end modal-left-open` / `end not-at-region` when it could not get back). Without paths: the family is empty (the default suite lists 0 cases).
-- Takes the family arguments list, from:, limit:, only: (scenarios/lua/family.lua).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("ui")

local function read_cases(path)
  local cases = {}
  if not path then return cases end
  local f = io.open(path, "r")
  if not f then return cases end
  for line in f:lines() do
    local _, _, name, base, actions = string.find(line, "^([^\t]+)\t([^\t]+)\t?(.*)$")
    if name then table.insert(cases, { name = name, base = base, actions = UI.split(actions or "", " ") }) end
  end
  f:close()
  return cases
end

local function block(f, i, action, ok, detail)
  f:write("action ", i, " ", action, " -> ", ok and "ok" or "nil", " ", string.gsub(tostring(detail or ""), "[\r\n]", " "), "\n")
  local t = port("ui_tree")
  if t then f:write(t) end
  f:flush()
end

--- The enabled buttons of the open modal window, as id chains ("0x../0x.."), bottom row first, rightmost first: cancel/close sits there.
--- Read from the window tree (rows `w <depth> <id> <kind> e=<0|1> x y w h`, header `modal=N:<id>`).
local function chain_of(stack, d)
  local c = stack[1]
  local i = 2
  while i <= d + 1 do c = c .. "/" .. stack[i]; i = i + 1 end
  return c
end

local function modal_buttons()
  local t = port("ui_tree")
  local out = {}
  if not t then return out end
  local _, _, mid = string.find(t, "modal=%d+:(0x%x+)")
  if not mid then return out end
  local stack, mdepth, found = {}, nil, {}
  for line in string.gfind(t, "[^\n]+") do
    local _, _, d, id, kind, e, x, y = string.find(line, "^w (%d+) (0x%x+) (%S+) e=(%d) (%-?%d+) (%-?%d+)")
    if d then
      d = tonumber(d)
      if mdepth and d <= mdepth then break end
      stack[d + 1] = id
      if not mdepth and id == mid then mdepth = d end
      if mdepth and kind == "btn" and e == "1" then
        table.insert(found, { x = tonumber(x), y = tonumber(y), chain = chain_of(stack, d) })
      end
    end
  end
  table.sort(found, function(a, b)
    if a.y ~= b.y then return a.y > b.y end
    return a.x > b.x
  end)
  for _, f in ipairs(found) do table.insert(out, f.chain) end
  return out
end

local function run_case(c, out)
  local f = io.open(out .. "/" .. c.name .. ".trace", "w")
  if not f then return fail_at(1, "cannot write the trace in " .. out) end
  f:write("case ", c.name, " base ", c.base, "\n")
  local ok = ui_base(c.base)
  block(f, 0, "load:" .. c.base, ok, "")
  if not ok then
    f:close()
    return
  end
  local i = 1
  while c.actions[i] do
    local a = c.actions[i]
    local r, d = ui_do(a)
    block(f, i, a, r, d)
    value("step" .. i, r and "ok" or "nil")
    i = i + 1
  end
  -- A modal dialog left open would keep its loop running after the script: close it as a player
  -- would, by clicking its buttons (the bottom row first, rightmost first: cancel/close sits there: cancel/close), since several dialogs ignore
  -- keys (cSC4DialogWinProcBase::DoWinProcMessage 0x1003d6bdc handles none); Esc is the fallback.
  local tries = 0
  while ui_modal_nest() > 0 and tries < 6 do
    local btns = modal_buttons()
    local b = btns[tries + 1]
    if b then
      ui_do("click:" .. b)
    else
      sc4test.key("esc")
    end
    ui_settle(5)
    tries = tries + 1
  end
  if ui_modal_nest() > 0 then
    f:write("end modal-left-open\n")
    f:close()
    return
  end
  -- The runner's reset expects the region screen (a case that cannot get back would be blamed on
  -- the next one): leave the city here and say so when that fails.
  if in_city() then leave_city() end
  if in_region() then f:write("end ok\n") else f:write("end not-at-region\n") end
  f:close()
end

--- The family loop of scenarios/lua/family.lua (list / from: / limit:), over the file's cases;
--- the runner tells a family by its call of run_family.
local function crawl_run_family(cases, out)
  local n = table.getn(cases)
  emit("family crawl.ui " .. n)
  if argval("list") then
    local i = 1
    while i <= n do
      emit("case crawl.ui." .. cases[i].name)
      i = i + 1
    end
    return
  end
  local first = argnum("from", 1)
  local last = first + argnum("limit", n) - 1
  if last > n then last = n end
  local i = first
  while i <= last do
    local c = cases[i]
    case("crawl.ui." .. c.name, function() run_case(c, out) end)
    i = i + 1
  end
end

main(function()
  crawl_run_family(read_cases(argval("paths")), argval("out", "/tmp"))
end)
