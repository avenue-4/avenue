// Makes `src/api.ts` take the desktop path: it reads `isTauri` once, when it loads, so every test file imports this
// module before the app's code. `mockIPC` then answers the commands in place of `src-tauri/src/lib.rs`.

const g = globalThis as unknown as { window: unknown; isTauri: boolean };
g.window = globalThis;
g.isTauri = true;
