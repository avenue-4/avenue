# QA tool (av-qa)

`crates/av-qa` is tooling for the agents that fix the game; it is not part of the game. It is a Code Mode
MCP server with a single tool, `execute`. The tool runs a short TypeScript script against a typed API.
The declarations are in `crates/av-qa/src/api.d.ts`; you can also get them from `av-qa api` or the
resource `av-qa://api.d.ts`.

## The loop

1. **Reproduce.** Use `game.template("basic")` or `game.loadFixture(...)`, then click, drag, key and
   `runMonths` until the bug shows.
2. **Look.** Read the state with `funds`, `date`, `zoneAt`, `lots`, `dump`, `snapshot("path")`,
   `windows`, `uiTree`, `checkInvariants`, `save` and `saveDiff`. Use `qa.live()` for the drawn frame:
   a hidden, muted avenue with screenshots.
3. **Fix and test.** Edit the code, then `qa.close(name)` so that the next call starts a host built
   from the new code, and replay the steps. Use `game.fixes.set(key, on)` to compare a community fix
   on and off.
4. **Record.** Turn the reproduction into a test with `game.expect(read, cmp, value)` followed by
   `qa.record("name", game, { behaviour, why })`. This writes `crates/av-e2e/tests/qa_<name>.rs`
   (an `e2e_test!`), which makes the same `Game` calls and asserts each expect. It also lists the file
   in `tests/it.rs`. Run it with `tools/sc4 test -p av-e2e --release --test it qa_<name>::`, then edit
   the Behaviour and Why lines.

## Sessions

- A session is a named headless game in a child process (`av-qa-host`). It lives across `execute`
  calls and across `av-qa run` processes.
- It ends after 30 idle minutes (the `idleMinutes` option) or on `qa.close`. `qa.sessions()` and the
  resource `av-qa://sessions` list the running ones.
- The host binary comes from the caller's build: `<target>/<profile>/av-qa-host`, where the target is
  the av-qa binary's own target dir and the profile defaults to av-qa's own. With `build: "auto"` it is
  rebuilt when the sources are newer. `host` names a binary explicitly.
- A session is deterministic unless you pass `deterministic: false`.
- The records and the work folders (saves, shots, logs) are under `$SC4QA_STATE`, which defaults to
  `$TMPDIR/av-qa`.

## Live games

`qa.live(name)` starts the avenue of the target dir with `AVENUE_BACKGROUND=1 AVENUE_MUTE=1` and
`AVENUE_QA_SOCKET`, using empty mod folders. No real input reaches it, and nothing captures the full
screen. It quits after `AVENUE_QA_IDLE_S` idle seconds, on `stop()`, or on `qa.close`. The QA mode is
off in deterministic runs. Build the app with `tools/sc4 build -p avenue --release`.

## Use

```sh
claude mcp add av-qa -- <target>/release/av-qa mcp
echo 'game.template("basic"); game.runMonths(1); game.population()' | av-qa run -
```

The sandbox has no fs, network, timers, `require` or `import`. `console.log` lines come before the
answer, which is the script's return value or its last expression, as JSON. A script stops after 600 s
(`timeoutSec`), and its output is cut at 90,000 characters. Errors name the script line.
