-- scenarios/lua/invariants.lua: the invariant check any scenario can call (use("invariants")).
--
-- Port-only: the original's test dylib registers `sc4test` too (with `binary = "original"`) but none of these
-- probes, so there the check is a no-op and a recording does not change; on the port a missing probe is a failure.
-- A failure is a `fail` line of the current case.
--   check_invariants()                 the city's own consistency (sc4test.invariants): funds, population, demand
--                                      and terrain finite and in range; every occupant of the occupant manager
--                                      alive in the store, none twice in a cell
--   check_invariants{save=true}        and save -> leave -> reload -> the same dump (prelude
--                                      expect_save_reload_same), then the reloaded city saved again gives the same
--                                      records as the first save, object addresses aside (sc4test.city_file,
--                                      sc4test.save_records_diff); it renames and reloads the city, so call it at
--                                      the end of a case or in a port-only case
--   check_invariants{original=true}    and every value of the case against the original's recording, when the
--                                      case has one (prelude compare_original)
-- Returns true when nothing failed, nil in the original.
--

--- Copies the file at `from` to `to` (binary); true when it worked.
local function copy_file(from, to)
  local f = io.open(from, "rb")
  if not f then return false end
  local text = f:read("*a")
  f:close()
  local g = io.open(to, "wb")
  if not g then return false end
  g:write(text)
  g:close()
  return true
end


--- The check itself (see the head of this file).
function check_invariants(opts)
  opts = opts or {}
  -- The original (and a run with no test kernel at all) has nothing to check.
  if sc4test == nil or sc4test.binary == "original" then return nil end
  -- A port kernel without the probe must not turn the check into a silent pass.
  if not port_has("invariants") then
    fail_at(2, "invariant: the port kernel has no sc4test.invariants probe")
    return false
  end
  local good = true
  local ok, msg = sc4test.invariants()
  if ok == false then
    fail_at(2, "invariant: " .. tostring(msg))
    good = false
  end
  if opts.save then
    local same = expect_save_reload_same()
    if same == false then good = false end
    if same ~= nil then
      -- The file still holds the first save (loading reads it, nothing writes it): a copy of it, then the reloaded
      -- city's own save over the same file. The probe leaves out what changes with every process: object
      -- addresses (the ids and references the serializer writes), the CRCs over them and the object order.
      local path = port("city_file")
      local first = type(path) == "string" and path .. ".first-save"
      local diff, why
      if not first or not copy_file(path, first) then
        diff = "the first save could not be copied (" .. tostring(path) .. ")"
      elseif call("SaveCity") ~= 0 then
        diff = "the second SaveCity failed"
      else
        frames(10)
        diff, why = sc4test.save_records_diff(first, path)
        if diff == nil and why ~= nil then diff = "the saves could not be compared: " .. tostring(why) end
      end
      if first then os.remove(first) end
      if diff then
        fail_at(2, "save -> reload -> save records differ: " .. diff)
        good = false
      end
    end
    ok, msg = sc4test.invariants()
    if ok == false then
      fail_at(2, "invariant after the reload: " .. tostring(msg))
      good = false
    end
  end
  if opts.original then
    local n = compare_original()
    if n and n > 0 then good = false end
  end
  return good
end
