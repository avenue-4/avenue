// What differs between the operating systems in the window's own text.

/** macOS (and iPadOS) write shortcuts with ⌘; Windows and Linux use Ctrl. */
export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);

/** The shortcut modifier as it is printed before a key: `⌘` or `Ctrl+`. */
export const MOD = isMac ? "⌘" : "Ctrl+";

/** Replaces the ⌘ the translations are written with by this system's modifier. */
export const withMod = (text: string): string => (isMac ? text : text.replaceAll("⌘", MOD));

export const isWindows = typeof navigator !== "undefined" && /Win/i.test(navigator.platform || navigator.userAgent);

/** `launch.rs` `POWERSHELL_QUOTES`: the characters PowerShell ends a single-quoted string with, `'` and the
 *  typographic `‘ ’ ‚ ‛`. */
const POWERSHELL_QUOTES = /['\u2018\u2019\u201A\u201B]/g;

/** `arg` in PowerShell single quotes, each quote character inside doubled (PowerShell reads two of them as one). */
const powershellQuoted = (arg: string): string => `'${arg.replace(POWERSHELL_QUOTES, (q) => q + q)}'`;

/** One word of a command line: PowerShell quoting on Windows, POSIX elsewhere. */
export function quoteArg(arg: string, windows = isWindows): string {
  if (windows) return arg !== "" && /^[A-Za-z0-9\-_.:=@]+$/.test(arg) ? arg : powershellQuoted(arg);
  return arg !== "" && /^[A-Za-z0-9\-_./:=@]+$/.test(arg) ? arg : `'${arg.replaceAll("'", "'\\''")}'`;
}

/** The launch command as it is pasted into a terminal: `$env:K='v'; & 'bin' args` in PowerShell, `K=v bin args`
 *  in a POSIX shell. */
export function commandText(env: [string, string][], bin: string, args: string[], windows = isWindows): string {
  if (windows) {
    const sets = env.map(([k, v]) => `$env:${k}=${quoteArg(v, true)}; `).join("");
    return `${sets}& ${powershellQuoted(bin)} ${args.map((a) => quoteArg(a, true)).join(" ")}`.trim();
  }
  return [...env.map(([k, v]) => `${k}=${quoteArg(v, false)}`), quoteArg(bin, false), ...args.map((a) => quoteArg(a, false))].join(" ");
}
