-- scenarios/diff/b0537_fire_engines_running.lua (B0537): fire engines dispatched to a small town with two fire
-- stations, with the automata let run (port: sc4test.automata_running; original: the runner's harness copy with
-- SC4E2E_AUTOMATA=1, original-automata/b0537_run1 and run2).
-- The original gives the same values either way: automata 0/24/0/0 until the dispatch, then 1/24/0/0; no fire lit.
-- Recipe: scenarios/lua/fire_engines.lua.
-- Recording: scenarios/evidence/original-snapshots/b0537.fire_engines_running.txt.
-- Run: tools/sc4diff.py scenarios/diff/b0537_fire_engines_running.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("fire_engines")
-- Gate (prelude original_gate): the case compares every value it writes with the original's recording right after
-- its body, and fails on a difference or a missing recording. The recipe's own end-of-case comparison does the same.
original_gate({ "b0537.fire_engines_running" })

main(function()
  fire_engines_case("b0537.fire_engines_running", true)
end)
