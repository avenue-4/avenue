-- scenarios/lua/prelude.lua: the shared prelude of every scenario.
--
-- One file runs unchanged in the original SimCity 4 Deluxe (Mac, `-LuaScript:`) and in the port.
-- The script server runs a scenario as a Lua 5.0 coroutine resumed once per framework tick
-- (cGZLuaScriptServer::OnTick 0x100647486), so `coroutine.yield()` is one frame. Every command
-- registered on the command server is `sc4app.<Name>(...)` and returns `status, result0, ...`
-- (command_lua_extension 0x100695c42; status 0 = success, 2 = failure, RZGameCmd.cpp:878).
-- Port-only checks live in an optional global `sc4test` table; scenarios use it under
-- `if sc4test then ... end`, so the original simply skips them.
--
-- Lua 5.0 rules (the game's version, "Lua 5.0" at 0xa13cae): no `#`, no `%` operator, no hex
-- literals (use tonumber("02000002", 16)), no string.match/gmatch/select, unpack(t) takes one
-- argument, varargs arrive in the implicit local `arg` table (with `arg.n`), and coroutines cannot
-- yield across pcall or any other C function.
--
-- Loaded with dofile from the scenario (see README.md). Result file format, one record per line,
-- flushed at once:
--   start <case>                  a case begins
--   ok <case>                     the case passed
--   fail <case> <line> <msg>      a failed expectation or a Lua error (one line per failure)
--   skip <case> <reason>          the case did not run its checks
--   value <key> <v>               a measured value (inside a case the key is "<case>.<key>")
--   note <text>                   free text for humans
--   done <ok> <fail> <skip>       the script reached finish()
-- A case with `start` and no verdict crashed or hung; a file without `done` did not finish.

SC4L = {}
local S = SC4L

-- ----------------------------------------------------------------------------------------------
-- Arguments. The game's `arg` is a userdata whose __index reads the CURRENT thread's argument
-- table (ScriptArgIndexEventHandler; ScriptArgSetupThreadArguments builds { [0]=path,
-- <key>=<value>, [i]=token, count=N+1 }), so it must be read here, in the script's own thread,
-- before any coroutine is created. The tokens are parsed again the same way, so stock Lua
-- (whose `arg` is a plain array) gives the same table.

S.args = {}
S.script = ""
if arg then
  S.script = arg[0] or ""
  local count = arg.count
  local i = 1
  while true do
    if count ~= nil and i >= count then break end
    local tok = arg[i]
    if tok == nil then break end
    local s = string.gsub(tok, "^[-/]+", "")
    local c = string.find(s, ":", 1, true)
    if c then
      S.args[string.sub(s, 1, c - 1)] = string.sub(s, c + 1)
    elseif s ~= "" then
      S.args[s] = true
    end
    i = i + 1
  end
end

--- The value of argument `key` (`key:value` on the -LuaScript line), or `default`.
function argval(key, default)
  local v = S.args[key]
  if v == nil or v == "" then return default end
  return v
end

--- The numeric value of argument `key`, or `default`.
function argnum(key, default)
  local v = tonumber(argval(key, ""))
  if v == nil then return default end
  return v
end

local function dirname(p)
  if not string.find(p, "/", 1, true) then return "." end
  local d = string.gsub(p, "/[^/]*$", "")
  if d == "" then return "/" end
  return d
end

-- The directory of this prelude: the chunk name of a dofile'd file is "@<path>".
do
  local src = ""
  if debug and debug.getinfo then
    local info = debug.getinfo(1, "S")
    if info and info.source then src = info.source end
  end
  if string.sub(src, 1, 1) == "@" then
    S.dir = dirname(string.sub(src, 2))
  else
    S.dir = argval("lualib", dirname(S.script) .. "/../lua")
  end
end

--- dofile of a sibling library in scenarios/lua/ (`use("family")`).
function use(name)
  dofile(S.dir .. "/" .. name .. ".lua")
end

-- ----------------------------------------------------------------------------------------------
-- The result file: argument result:<path>, else $SC4LUA_RESULT, else "<script>.result".

local function default_result_path()
  local env = nil
  if os.getenv then env = os.getenv("SC4LUA_RESULT") end
  if env and env ~= "" then return env end
  if S.script ~= "" then return S.script .. ".result" end
  return "sc4lua.result"
end

S.result_path = argval("result", default_result_path())
if argval("append") then
  S.out = io.open(S.result_path, "a")
else
  S.out = io.open(S.result_path, "w")
end
if not S.out then S.out = io.stdout end

S.n_ok, S.n_fail, S.n_skip = 0, 0, 0
S.case = nil
S.case_values, S.case_order = {}, {}
S.case_fails = 0
S.case_skip = nil
-- original_gate: the gated case names, and the top-level cases met and run so far, in file order.
S.gate, S.cases_seen, S.cases_run = {}, 0, 0
S.timescale = argnum("timescale", 1)

local function one_line(s)
  s = string.gsub(tostring(s), "[\r\n\t]+", " ")
  return s
end

local function word(s)
  s = string.gsub(one_line(s), " ", "_")
  if s == "" then return "-" end
  return s
end

--- Writes one raw line to the result file and flushes it (os.exit does not flush for us).
function emit(line)
  S.out:write(one_line(line), "\n")
  S.out:flush()
end

function note(text)
  emit("note " .. one_line(text))
end

--- `value <key> <v>`; inside a case the key is prefixed with the case name.
function value(key, v)
  local k = word(key)
  if v == nil then v = "nil" end
  if S.case then
    -- Kept per case for compare_original (the key without the case prefix, the value as written).
    local short = k
    if not S.case_values[short] then table.insert(S.case_order, short) end
    S.case_values[short] = one_line(v)
    k = S.case .. "." .. k
  end
  emit("value " .. k .. " " .. one_line(v))
end

local function line_of(level)
  if debug and debug.getinfo then
    local info = debug.getinfo(level + 1, "l")
    if info and info.currentline and info.currentline > 0 then return info.currentline end
  end
  return 0
end

-- Counts one check of the current case (an expect that ran, whatever its result).
local function count_check()
  if S.case then S.case_checks = (S.case_checks or 0) + 1 end
end

local function record_fail(line, msg)
  count_check()
  emit("fail " .. (S.case or "-") .. " " .. tostring(line) .. " " .. one_line(msg))
  if S.case then
    S.case_fails = S.case_fails + 1
  else
    S.n_fail = S.n_fail + 1
  end
end

--- Records a failure at the caller `level` frames up (1 = the function calling fail_at).
function fail_at(level, msg)
  record_fail(line_of(level + 1), msg)
end

--- Soft check: a false `cond` writes a `fail` line (with the caller's line) and the case goes on.
function expect(cond, msg)
  count_check()
  if not cond then
    record_fail(line_of(2), msg or "expectation failed")
    return false
  end
  return true
end

function expect_eq(got, want, msg)
  count_check()
  if got ~= want then
    record_fail(line_of(2), (msg or "values differ") .. " (got " .. tostring(got) .. ", want " .. tostring(want) .. ")")
    return false
  end
  return true
end

--- Marks the current case skipped; use as `return skip("why")`.
function skip(reason)
  S.case_skip = reason or "skipped"
end

--- Declares the current case dump-only: it records values for an offline comparison with the original
--- (tools/sc4diff.py) and checks nothing itself, for the reason given. Without it, a case that ran no
--- expect and compared nothing with the original's recording fails the run under SC4_NO_SKIP.
function dump_only(reason)
  S.case_dump_only = reason or "dump only"
end

-- A Lua error becomes a fail line: "<chunk>:<line>: <msg>" gives the line.
local function record_error(err)
  if type(err) ~= "string" then err = tostring(err) end
  local _, _, ln = string.find(err, ":(%d+): ")
  record_fail(tonumber(ln) or 0, "lua error: " .. err)
end

-- Runs fn protected. pcall would forbid the yields inside (Lua 5.0 cannot yield across a C call),
-- so fn runs in its own coroutine and every yield of it is passed on to the script server. The
-- game's coroutine table is nsGZLua5ThreadLib's (create returns a thread id, resume(id) returns
-- true or false+message, status(id) is "suspended" while it can be resumed); stock Lua's works the
-- same way through these calls. If create fails, fn runs unprotected: an error then ends the
-- script and the runner sees a `start` without a verdict.
local function run_protected(fn)
  local okc, co = pcall(coroutine.create, fn)
  if not okc or co == nil or co == -1 then
    if not S.warned_unprotected then
      S.warned_unprotected = true
      note("coroutine.create failed; cases run unprotected")
    end
    fn()
    return true
  end
  while true do
    local ok, err = coroutine.resume(co)
    if not ok then return false, err end
    if coroutine.status(co) ~= "suspended" then return true end
    coroutine.yield()
  end
end

-- original_gate (below): compares the case that just ran with the original's recording. Port only (in the
-- original the recording is what its own runs wrote); a case that skipped itself is left alone, and a case
-- that does not start from the state the recording started from (`in_order` false) is only noted, unless it
-- ran alone (`alone`: `only:` left every other case out) and the original's recording of that case run alone
-- exists (scenarios/evidence/original-snapshots-alone/<case>.txt): then it gates on that recording.
local function gate_original(in_order, alone)
  if sc4test == nil or sc4test.binary == "original" or S.case_skip then return end
  if not in_order then
    if alone and original_snapshot_path(S.case, true) then
      count_check()
      if compare_original(true) == nil then
        record_fail(0, "original gate: no readable recording of the original for " .. S.case .. " run alone")
      end
      return
    end
    note("original gate: " .. S.case .. " not compared, a case before it did not run in this process")
    return
  end
  count_check()
  if compare_original() == nil then
    record_fail(0, "original gate: no recording of the original for " .. S.case)
  end
end

--- Runs one named case: `start`, then `ok`, `skip` or the `fail` lines it produced.
function case(name, fn)
  name = word(name)
  -- A top-level case runs in order when every case of the file before it ran in this process too.
  local top = S.case == nil
  if top then S.cases_seen = S.cases_seen + 1 end
  local only = argval("only")
  if only and not string.find(name, only, 1, true) then return nil end
  if top then S.cases_run = S.cases_run + 1 end
  local in_order = top and S.cases_run == S.cases_seen
  -- Alone: the first and only case run in this process, although cases come before it in the file.
  local alone = top and only ~= nil and S.cases_run == 1 and not in_order
  local outer, outer_fails, outer_skip = S.case, S.case_fails, S.case_skip
  local outer_values, outer_order, outer_checks = S.case_values, S.case_order, S.case_checks
  local outer_dump_only = S.case_dump_only
  S.case, S.case_fails, S.case_skip, S.case_checks, S.case_dump_only = name, 0, nil, 0, nil
  S.case_values, S.case_order = {}, {}
  emit("start " .. name)
  local ok, err = run_protected(fn)
  if not ok then record_error(err) end
  if S.gate[name] then gate_original(in_order, alone) end
  local verdict
  if S.case_fails > 0 then
    S.n_fail = S.n_fail + 1
    verdict = "fail"
  elseif S.case_skip then
    emit("skip " .. name .. " " .. one_line(S.case_skip))
    S.n_skip = S.n_skip + 1
    verdict = "skip"
  else
    -- On the port, a case that ran no expect only records values: it proves nothing until sc4diff compares
    -- them with the original's recording, so the runner reports it apart from the checked cases, and fails
    -- the run under SC4_NO_SKIP (the merge gate) unless the case declared itself dump-only (`dump_only`).
    if sc4test ~= nil and S.case_checks == 0 then
      if S.case_dump_only then
        emit("note dump-only " .. name .. " " .. one_line(S.case_dump_only))
      else
        emit("note unchecked " .. name)
      end
    end
    emit("ok " .. name)
    S.n_ok = S.n_ok + 1
    verdict = "ok"
  end
  S.case, S.case_fails, S.case_skip = outer, outer_fails, outer_skip
  S.case_values, S.case_order, S.case_checks = outer_values, outer_order, outer_checks
  S.case_dump_only = outer_dump_only
  return verdict
end

--- Writes `done`, closes the file and ends the process (os.exit; argument noexit keeps it alive).
function finish(code)
  emit("done " .. S.n_ok .. " " .. S.n_fail .. " " .. S.n_skip)
  if S.out ~= io.stdout then S.out:close() end
  if code == nil then
    if S.n_fail > 0 then code = 1 else code = 0 end
  end
  if not argval("noexit") then os.exit(code) end
end

--- The scenario body: protected like a case (an error outside any case is a `fail -` line), with
--- the automation switches set first, then finish().
function main(fn)
  wait_until(function() return sc4app ~= nil end, 60)
  if argval("popups") ~= "on" and has_cmd("SetPopupModalDialogsEnabled") then
    -- SC4SetPopupModalDialogsEnabled (0x100038e8c): the original's switch for automation.
    sc4app.SetPopupModalDialogsEnabled(false)
  end
  local ok, err = run_protected(fn)
  if not ok then record_error(err) end
  finish()
end

-- ----------------------------------------------------------------------------------------------
-- The original's recording. scenarios/evidence/original-snapshots/<case>.txt holds every `value`
-- line the ORIGINAL wrote for the case (key without the case prefix), merged from two runs of it
-- by tools/sc4origsnap.py:
--   value <key> <v>          both runs wrote v: the port must write exactly v
--   range <key> <lo> <hi>    the runs wrote different numbers: nondeterministic in the original,
--                            the port's number must be within [lo, hi]
--   vary <key> <v>           the runs wrote different non-numbers: one line per value seen
--   optional <key>           only one run wrote the key: the port may leave it out
-- Argument original_snapshots:<dir> moves the directory; original_fails:<n> (default 20) is how
-- many differences become `fail` lines (every one is a `note original-diff` line).

--- Makes the named cases of this script gate on the original's recording: right after its body, each of
--- them compares every value it wrote with the recording (compare_original) and fails on a difference, or
--- when there is no recording. Call it once at the top of the script, with full case names. Port only.
--- A recording comes from whole-script runs of the original, and the test dylib's clock moves only on the
--- game's own reads, so each case starts from the clock state the cases before it leave: a gated case is
--- compared only when every case before it in the script ran in this process too (not under an `only:`
--- that left one out). A case run alone under `only:` is compared with the original's own run of it alone
--- (scenarios/evidence/original-snapshots-alone/<case>.txt) when that exists. That is also why scripts gate their first case, and a later case only when it and
--- every case before it match the recording.
function original_gate(names)
  local i = 1
  while names[i] do
    S.gate[names[i]] = true
    i = i + 1
  end
end

--- Path of the original's recording of case `name` (nil when there is none); with `alone`, the recording of
--- the case run alone (`only:<case>` on the original), which starts from the clock state of a fresh process.
function original_snapshot_path(name, alone)
  local dir
  if alone then
    dir = argval("original_snapshots_alone", S.dir .. "/../evidence/original-snapshots-alone")
  else
    dir = argval("original_snapshots", S.dir .. "/../evidence/original-snapshots")
  end
  local path = dir .. "/" .. name .. ".txt"
  local f = io.open(path, "r")
  if not f then return nil end
  f:close()
  return path
end

--- Parses a recording: { order = { key... }, want = { key = { kind, a, b | set } } }.
function read_original_snapshot(path)
  local f = io.open(path, "r")
  if not f then return nil end
  local r = { order = {}, want = {} }
  for line in f:lines() do
    local _, _, kind, key, rest = string.find(line, "^(%a+) (%S+) ?(.*)$")
    if kind == "value" or kind == "range" or kind == "vary" or kind == "optional" then
      local w = r.want[key]
      if not w then
        w = { kind = kind, set = {} }
      end
      if w.kind == "optional" and kind ~= "optional" then w.kind = kind end
      if not r.want[key] then
        r.want[key] = w
        table.insert(r.order, key)
      end
      if kind == "optional" then
        w.optional = true
      elseif kind == "value" then
        w.v = rest
      elseif kind == "range" then
        local _, _, lo, hi = string.find(rest, "^(%S+) (%S+)$")
        w.lo, w.hi = tonumber(lo), tonumber(hi)
      else
        w.set[rest] = true
        w.list = (w.list and (w.list .. " | ") or "") .. rest
      end
    end
  end
  f:close()
  return r
end

--- How `got` (the port's value, nil when missing) differs from the original's `w`; nil if it
--- does not.
local function original_mismatch(got, w)
  if got == nil then
    if w.optional then return nil end
    return "missing in the port"
  end
  if w.kind == "optional" then return nil end
  if w.kind == "value" then
    if got ~= w.v then return "port " .. got .. ", original " .. w.v end
  elseif w.kind == "range" then
    local n = tonumber(got)
    if n == nil or w.lo == nil or n < w.lo or n > w.hi then
      return "port " .. got .. ", original " .. tostring(w.lo) .. ".." .. tostring(w.hi) .. " (nondeterministic in the original)"
    end
  elseif not w.set[got] then
    return "port " .. got .. ", original one of " .. w.list .. " (nondeterministic in the original)"
  end
  return nil
end

--- Compares every `value` the current case wrote with the original's recording of the case: the
--- same keys on both sides, each value exact (or within the original's own variation). Does
--- nothing when there is no recording. Returns the number of differences (nil: no recording).
function compare_original(alone)
  if not S.case then return nil end
  local path = original_snapshot_path(S.case, alone)
  if not path then
    note("no original recording for " .. S.case)
    return nil
  end
  local r = read_original_snapshot(path)
  local limit = argnum("original_fails", 20)
  local n, total, first = 0, 0, nil
  local function differ(key, why)
    n = n + 1
    if not first then first = key end
    emit("note original-diff " .. key .. " " .. why)
    if n <= limit then fail_at(1, "differs from the original: " .. key .. ": " .. why) end
  end
  local i = 1
  while r.order[i] do
    local key = r.order[i]
    total = total + 1
    local why = original_mismatch(S.case_values[key], r.want[key])
    if why then differ(key, why) end
    i = i + 1
  end
  -- Fields newer than the recording (RECENT_SNAPSHOT_FIELDS, play.lua): a recording with none of
  -- them was made before they existed, and the port's are noted, not counted.
  local function recent(key)
    local _, _, tail = string.find(key, "%.([^%.]+)$")
    return RECENT_SNAPSHOT_FIELDS ~= nil and RECENT_SNAPSHOT_FIELDS[tail or key] ~= nil
  end
  -- The deep-state keys (grid_*, occ_*, lots_hash, dept_hash): a recording with none of them is
  -- pre-upgrade; once it has any, every one of them is compared strictly.
  local function deep(key)
    local _, _, tail = string.find(key, "%.([^%.]+)$")
    tail = tail or key
    return string.find(tail, "^grid_") ~= nil or string.find(tail, "^occ_") ~= nil
      or tail == "lots_hash" or tail == "dept_hash"
  end
  local knows_recent, knows_deep = false, false
  i = 1
  while r.order[i] do
    if recent(r.order[i]) then knows_recent = true end
    if deep(r.order[i]) then knows_deep = true end
    i = i + 1
  end
  local predates = 0
  i = 1
  while S.case_order[i] do
    local key = S.case_order[i]
    if not r.want[key] then
      if (not knows_recent and recent(key)) or (not knows_deep and deep(key)) then
        predates = predates + 1
      else
        total = total + 1
        differ(key, "port only (" .. S.case_values[key] .. "), the original did not write it")
      end
    end
    i = i + 1
  end
  if predates > 0 then
    note("original recording of " .. S.case .. " predates " .. predates .. " port value(s) (RECENT_SNAPSHOT_FIELDS)")
  end
  if n > limit then
    fail_at(1, n .. " of " .. total .. " values differ from the original's recording (first: " .. first .. ")")
  end
  note("original comparison " .. S.case .. ": " .. n .. " of " .. total .. " differ")
  return n
end

-- ----------------------------------------------------------------------------------------------
-- Waiting. Timeouts are wall-clock seconds (os.time), scaled by argument timescale:<f>: headless
-- frames can be much faster or slower than real time, while the game's timers are wall-clock.

function frames(n)
  n = n or 1
  local i = 0
  while i < n do
    coroutine.yield()
    i = i + 1
  end
end

function has_cmd(name)
  return sc4app ~= nil and sc4app[name] ~= nil
end

--- Yields until pred() is true; false after `timeout` seconds or `max_frames` frames.
function wait_until(pred, timeout, max_frames)
  local limit = (timeout or 60) * S.timescale
  local t0 = os.time()
  local i = 0
  while not pred() do
    if (max_frames and i >= max_frames) or os.difftime(os.time(), t0) > limit then return false end
    coroutine.yield()
    i = i + 1
  end
  return true
end

--- Yields until `sc4app[name]` exists (commands come and go with their owners).
function wait_cmd(name, timeout)
  return wait_until(function() return has_cmd(name) end, timeout or 60)
end

function wait_no_cmd(name, timeout)
  return wait_until(function() return not has_cmd(name) end, timeout or 60)
end

-- ----------------------------------------------------------------------------------------------
-- Commands.

--- `sc4app[name](...)`: status and results; nil when the command is not registered.
function call(name, ...)
  if not has_cmd(name) then return nil end
  return sc4app[name](unpack(arg))
end

--- Like call, but a status other than 0 (or a missing command) is a `fail`; returns the results.
function must(name, ...)
  if not has_cmd(name) then
    fail_at(2, "command " .. name .. " is not registered")
    return nil
  end
  local r = { sc4app[name](unpack(arg)) }
  if r[1] ~= 0 then fail_at(2, name .. " status " .. tostring(r[1])) end
  return r[2], r[3], r[4], r[5], r[6]
end

--- GetAppState's state (0 startup, 1 region, 2 city per the original's runs), or nil.
function app_state()
  local st, s = call("GetAppState")
  if st == 0 then return s end
  return nil
end

--- GetSimulationDate (SC4Simulator.cpp:174): one result per field name ("number" -> the day
--- number, e.g. 2453833; "year", "month", "day of month" -> 2006 4 7; no argument -> the status
--- only; measured in the Mac original, kernel/K10). nil when the command is missing or returns
--- nothing (it returned no payload in the Windows original, per OpenSC4
--- docs/ops/lua-commands.md, so scenarios must treat the date as optional).
function sim_day()
  local st, d = call("GetSimulationDate", "number")
  if st ~= 0 or type(d) ~= "number" then return nil end
  return d
end

function sim_date()
  local st, y, m, d = call("GetSimulationDate", "year", "month", "day of month")
  if st ~= 0 or type(y) ~= "number" then return nil end
  return y, m, d
end

--- Yields until the simulation date moved `n` days. false when it did not (or no date exists).
function days(n, timeout)
  local d0 = sim_day()
  if d0 == nil then
    value("date_unavailable", 1)
    return false
  end
  return wait_until(function()
    local d = sim_day()
    return d ~= nil and d >= d0 + n
  end, timeout or (60 + 10 * n))
end

--- Yields until the calendar month moved `n` times.
function months(n, timeout)
  local y0, m0 = sim_date()
  if y0 == nil then
    value("date_unavailable", 1)
    return false
  end
  local start = y0 * 12 + m0
  return wait_until(function()
    local y, m = sim_date()
    return y ~= nil and y * 12 + m >= start + n
  end, timeout or (120 + 300 * n))
end

-- ----------------------------------------------------------------------------------------------
-- Region and city. The region screen registers LoadRegion/LoadCity only while it exists
-- (SC4WinRegionScreen.cpp:1926-1939) and View3DWin registers QuitCity only while a city is open,
-- so the presence of those commands tells where the game is.

S.load_timeout = argnum("load_timeout", 300)
S.settle_frames = argnum("settle", 30)

function in_city()
  return has_cmd("QuitCity")
end

function in_region()
  return has_cmd("LoadCity") and not has_cmd("QuitCity")
end

-- The region the last open_region brought up (nil until then: the script cannot read which region
-- the game opened at boot).
local ACTIVE_REGION = nil

--- LoadRegion <name>, waiting for the region screen to come back. true when it is up.
function open_region(name)
  if not wait_until(function() return in_region() or in_city() end, S.load_timeout) then
    fail_at(2, "no region screen after " .. S.load_timeout .. " s")
    return false
  end
  if in_city() then leave_city() end
  if name == nil or name == "" then return in_region() end
  local st = call("LoadRegion", name)
  if st ~= 0 then
    fail_at(2, "LoadRegion " .. name .. " status " .. tostring(st))
    return false
  end
  -- Another region rebuilds the region screen (its commands vanish and come back); the active
  -- one returns at once, the screen is not rebuilt. The short wait only notices the first case,
  -- so it is skipped for the region this script already opened: on the active region it would
  -- spend its whole 5 s of wall time on the region screen, where the region's timers (the
  -- radio's fade and gap between songs) keep running.
  if name ~= ACTIVE_REGION then wait_no_cmd("LoadCity", 5) end
  if not wait_cmd("LoadCity", S.load_timeout) then
    fail_at(2, "region " .. name .. " did not come up")
    return false
  end
  ACTIVE_REGION = name
  frames(S.settle_frames)
  return true
end

--- LoadCity <name> <small|medium|large|any> [empty|full] (cSC4WinRegionScreen::ProcessCommand
--- 0x10023a1fc -> LaunchCity 0x10023b366). "" takes the first matching tile. Returns the
--- city's name, or nil.
function enter_city(name, size, established)
  if in_city() then leave_city() end
  if not wait_cmd("LoadCity", S.load_timeout) then
    fail_at(2, "LoadCity never registered")
    return nil
  end
  local st, got
  if established then
    st, got = sc4app.LoadCity(name or "", size or "any", established)
  else
    st, got = sc4app.LoadCity(name or "", size or "any")
  end
  if st ~= 0 then
    fail_at(2, "LoadCity '" .. tostring(name) .. "' status " .. tostring(st))
    return nil
  end
  if not wait_until(in_city, S.load_timeout) then
    fail_at(2, "city '" .. tostring(name) .. "' did not open in " .. S.load_timeout .. " s")
    return nil
  end
  frames(S.settle_frames)
  return got or name
end

--- A fresh unfounded tile of the region: LoadCity "" <size> empty.
function new_city(size)
  return enter_city("", size or "small", "empty")
end

--- QuitCity true, back to the region screen. The command calls RequestGoToRegionView(!arg)
--- (View3DWin 0x6a935e39): `QuitCity false` asks the "leave the city?" question, which is refused
--- with popups off, so it returns 0 and the city stays (measured in the Mac original, kernel/K10).
function leave_city()
  if not in_city() then return true end
  local st = call("QuitCity", true)
  if st ~= 0 then
    fail_at(2, "QuitCity status " .. tostring(st))
    return false
  end
  if not wait_until(in_region, S.load_timeout) then
    fail_at(2, "no region screen after QuitCity")
    return false
  end
  frames(S.settle_frames)
  return true
end

--- GetCitySize: width and depth in cells (64 when unknown).
function city_size()
  local st, w, h = call("GetCitySize")
  if st == 0 and type(w) == "number" and w > 0 then return w, h end
  return 64, 64
end

-- ----------------------------------------------------------------------------------------------
-- Occupant counts. GetOccupantCount builds a cSC4StringSpecificationOccupantFilter from its
-- string arguments (BuildSpecification 0x1000a740c): type names ("Building", "Network",
-- "PowerPole", ...) and one box. "Cell:"/"CellRect:" divide by 16 (an original bug, kept), so
-- boxes are given in world units with "Rect:"; the last number needs a trailing space or it
-- reads as 0 (SplitToken, also the original's behavior).

function rect_spec(x1, z1, x2, z2)
  return string.format("Rect:%d %d %d %d ", x1 * 16, z1 * 16, (x2 + 1) * 16, (z2 + 1) * 16)
end

--- Occupants of `kinds` (a name or a list of names) in the inclusive cell rectangle; nil when
--- the command failed.
function count(kinds, x1, z1, x2, z2)
  local a = {}
  if type(kinds) == "table" then
    local i = 1
    while kinds[i] do
      table.insert(a, kinds[i])
      i = i + 1
    end
  else
    table.insert(a, kinds)
  end
  if x1 == nil then
    local w, h = city_size()
    x1, z1, x2, z2 = 0, 0, w - 1, h - 1
  end
  table.insert(a, rect_spec(x1, z1, x2, z2))
  local st, n = call("GetOccupantCount", unpack(a))
  if st ~= 0 then return nil end
  return n
end

-- ----------------------------------------------------------------------------------------------
-- Port-only checks. `sc4test` is registered only by the port's test kernel; every helper here is
-- a no-op (nil) in the original. Expected entries (the kernel's contract):
--   sc4test.funds() -> number                    current funds
--   sc4test.dump(path) -> bool                    the state dump (e2e format) to a file
--   sc4test.save_reload_same() -> bool, msg       save, reload, compare dumps (paused)
--   sc4test.cell(x, z) -> kind, detail            "network"/"zone"/"building"/"empty", detail
--   sc4test.power(x, z) -> powered, wired         0/1 each: IsPowered/IsWired of the power simulator
--   sc4test.tool() -> string|nil                  class of View3DWin's current input control
--   sc4test.lot_ids() -> { id, ... }              LotConfigurationManager's lot IIDs
--   sc4test.not_ported() -> number                entries in sc4app::not_ported::reported()

function port_has(name)
  return sc4test ~= nil and sc4test[name] ~= nil
end

function port(name, ...)
  if not port_has(name) then return nil end
  return sc4test[name](unpack(arg))
end

--- Invariant (3) of the design: while paused, funds drop by exactly the cost a command returned.
function costed(name, ...)
  local f0 = port("funds")
  if not has_cmd(name) then
    fail_at(2, "command " .. name .. " is not registered")
    return nil
  end
  local r = { sc4app[name](unpack(arg)) }
  if r[1] ~= 0 then fail_at(2, name .. " status " .. tostring(r[1])) end
  value(name .. ".cost", r[2])
  if f0 ~= nil and r[1] == 0 and type(r[2]) == "number" then
    local f1 = port("funds")
    if f0 - f1 ~= r[2] then
      fail_at(2, name .. " funds delta " .. tostring(f0 - f1) .. " ~= cost " .. tostring(r[2]))
    end
  end
  return r[1], r[2], r[3]
end

-- A command that answers a cost but does not charge it: status 0 and, while paused, the funds
-- unchanged. Demolish is one (B0018): cGZToolCommandSystemSupport::DoMessage 0x1007074de only
-- stores DemolishRegion's cost in output 0 and never reaches the budget (only the bulldozer tool,
-- cSC4ViewInputControlDemolish::OnMouseUpL 0x1003ccdc2, charges it); the original's own run of
-- play/cities.lua on Kensington answered cost 116 with funds 31882 before and after.
function uncharged(name, ...)
  local f0 = port("funds")
  if not has_cmd(name) then
    fail_at(2, "command " .. name .. " is not registered")
    return nil
  end
  local r = { sc4app[name](unpack(arg)) }
  if r[1] ~= 0 then fail_at(2, name .. " status " .. tostring(r[1])) end
  value(name .. ".cost", r[2])
  if f0 ~= nil and r[1] == 0 then
    local f1 = port("funds")
    if f0 ~= f1 then
      fail_at(2, name .. " charged " .. tostring(f0 - f1) .. " (the original charges nothing; cost " .. tostring(r[2]) .. ")")
    end
  end
  return r[1], r[2], r[3]
end

--- Invariant (6): save -> reload -> same dump.
function expect_save_reload_same()
  if not port_has("save_reload_same") then return nil end
  local same, msg = sc4test.save_reload_same()
  -- The plumbing simulator's watered/unwatered building counts are not saved (B0279):
  -- cSC4PlumbingSimulator::Write (0x10009cdd8) and Read (0x10009d0a6) never touch +0x22c or
  -- +0x230, which GetNumUnwateredBuildings (0x1000a1272) subtracts and GetNumWateredBuildings
  -- (0x1000a1266) reads; only the constructor (0 and 0, 0x10009bc9e) and DoIdle write them. A
  -- reloaded city reads 0 until the next unpaused DoIdle, in the original too, so a lone
  -- difference in those two fields of the `sim plumbing` record is the original's behaviour.
  if not same and type(msg) == "string" then
    local _, _, n, a, b = string.find(msg, "^(%d+) difference%(s%); first: sim plumbing: a: (.-) | b: (.*)$")
    local function strip(r) return (string.gsub(r, " u?n?watered=%-?%d+", "")) end
    if n == "1" and strip(a) == strip(b) then
      value("save_reload.plumbing_counts", a .. " | " .. b)
      same = true
    end
  end
  if not same then fail_at(2, "save/reload differs: " .. tostring(msg)) end
  return same
end
