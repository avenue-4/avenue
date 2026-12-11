// Behaviour: the command the window copies quotes every word for the shell it is pasted into, exactly as
// `launch.rs` `format_command` does: in PowerShell each quote character PowerShell ends a string with (`'` and the
// typographic `‘ ’ ‚ ‛`) is doubled inside the quoted word, in the program, the arguments and the values; in a POSIX
// shell only `'` ends a quoted word. Paths with spaces, parentheses and non-ASCII letters are quoted whole.
// Why: PowerShell ends a single-quoted string at a typographic quote too, so a folder such as `O’Brien` cut the
// copied command in two and ran the rest of the path as a command.

import assert from "node:assert/strict";
import { test } from "node:test";

import { commandText, quoteArg } from "../src/platform";
import { launcherFile } from "./source";

test("typographic quotes never end a PowerShell word", () => {
  const args = ["-UserDir:C:\\Users\\O’Brien\\SC4", "‘a’‚b‛'c"];
  const env: [string, string][] = [["AVENUE_GAMEDATA", "D:\\Jogos\\Sim’s City"]];
  // The same command and the same expected text as the Rust test of `format_command`.
  assert.equal(
    commandText(env, "C:\\Users\\O’Brien\\Avenue\\avenue.exe", args, true),
    "$env:AVENUE_GAMEDATA='D:\\Jogos\\Sim’’s City'; & 'C:\\Users\\O’’Brien\\Avenue\\avenue.exe' '-UserDir:C:\\Users\\O’’Brien\\SC4' '‘‘a’’‚‚b‛‛''c'",
  );
  assert.match(launcherFile("src-tauri/src/launch.rs"), /fn typographic_quotes_never_end_a_powershell_word\(\)/);
  assert.equal(quoteArg("/a/O’Brien/avenue", false), "'/a/O’Brien/avenue'", "a POSIX shell only ends a word at '");
  assert.equal(quoteArg("it's", false), "'it'\\''s'");
});

test("paths with spaces, parentheses and non-ASCII letters are quoted whole on both shells", () => {
  const env: [string, string][] = [
    ["AVENUE_GAMEDATA", "C:\\Program Files (x86)\\SimCity 4 Deluxe"],
    ["AVENUE_MODS", "/Users/José/My Cities"],
  ];
  assert.equal(
    commandText(env, "C:\\Program Files (x86)\\Avenue\\avenue.exe", ["-w"], true),
    "$env:AVENUE_GAMEDATA='C:\\Program Files (x86)\\SimCity 4 Deluxe'; $env:AVENUE_MODS='/Users/José/My Cities'; & 'C:\\Program Files (x86)\\Avenue\\avenue.exe' -w",
  );
  assert.equal(
    commandText(env, "/Applications/Avenue (beta).app/avenue", ["-w", "--ui-theme", "classic"], false),
    "AVENUE_GAMEDATA='C:\\Program Files (x86)\\SimCity 4 Deluxe' AVENUE_MODS='/Users/José/My Cities' '/Applications/Avenue (beta).app/avenue' -w --ui-theme classic",
  );
  assert.equal(quoteArg("", true), "''", "an empty word stays a word");
  assert.equal(quoteArg("", false), "''");
});
