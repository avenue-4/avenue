-- scenarios/diff/b0537_fire_engines.lua (B0537): fire engines dispatched to a small town with two fire stations,
-- with the automata held paused before every step (the harness default on both binaries; the original's recording is
-- its normal harness's run, original-automata/b0537_held).
-- The original gives the same values either way: automata 0/24/0/0 until the dispatch, then 1/24/0/0; no fire lit.
-- Recipe: scenarios/lua/fire_engines.lua. Recording: scenarios/evidence/original-snapshots/b0537.fire_engines.txt.
-- Run: tools/sc4diff.py scenarios/diff/b0537_fire_engines.lua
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
original_gate({ "b0537.fire_engines" })

main(function()
  fire_engines_case("b0537.fire_engines", false)
end)
