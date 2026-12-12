// One launch at a time: Play pressed again while `launch_game` has not answered joins that call instead of invoking
// the command a second time (which could only answer "Avenue is already running").

/** `run`, at most one call at a time: a call made while one is pending gets that call's promise and runs nothing.
 *  Once the call settles (resolved or rejected) the next one runs. A `run` that throws before returning its promise
 *  is a rejection like any other. */
export function oneAtATime<A extends unknown[], R>(run: (...args: A) => Promise<R>): (...args: A) => Promise<R> {
  let pending: Promise<R> | null = null;
  return (...args: A) => {
    if (pending) return pending;
    const call: Promise<R> = (async () => run(...args))().finally(() => {
      if (pending === call) pending = null;
    });
    pending = call;
    return call;
  };
}

/** What the shortcut needs to know of the window. */
export interface ShortcutState {
  running: boolean;
  env: { gameData: { valid: boolean }; binary: { path: string | null } } | null;
  /** A modal dialog is open ([`modalOpen`]). */
  modalOpen: boolean;
  /** The engine is being installed or updated (Play waits for it). */
  engineBusy?: boolean;
}

/** The Play page's "fix first": the game data or the engine is missing (or the environment not read yet). */
export function playBlocked(env: ShortcutState["env"]): boolean {
  return !(env?.gameData.valid ?? false) || !env?.binary.path;
}

/** Whether ⌘/Ctrl+Enter may launch: only when the Play key would (the game not running, nothing to fix first) and
 *  no dialog is open, where the keys belong to the dialog. */
export function canLaunchFromShortcut(now: ShortcutState): boolean {
  return !now.running && !now.engineBusy && !playBlocked(now.env) && !now.modalOpen;
}

/** Whether a modal dialog (`aria-modal="true"`, as the launcher's `Dialog` renders it) is open. */
export function modalOpen(): boolean {
  return typeof document !== "undefined" && document.querySelector('[aria-modal="true"]') !== null;
}
