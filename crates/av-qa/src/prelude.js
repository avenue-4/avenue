// The API objects of a av-qa script (api.d.ts), over the engine's native `__call`. The engine fills in the
// operation lists, the ids and the default session name before it runs this.
(function () {
  "use strict";
  const g = globalThis;
  const native = g.__call;
  const log = g.__log;
  const settle = g.__settle;
  delete g.__call;
  delete g.__log;
  delete g.__settle;

  const SESSION_OPS = __SESSION_OPS__;
  const LIVE_OPS = __LIVE_OPS__;
  const IDS = __IDS__;
  const DEFAULT_SESSION = __DEFAULT_SESSION__;

  const bigints = (_k, x) => (typeof x === "bigint" ? x.toString() : x);
  const call = (op, args) => JSON.parse(native(op, JSON.stringify(args, bigints)));
  const show = (x) => {
    if (typeof x === "string") return x;
    if (x === undefined) return "undefined";
    if (x instanceof Error) return x.name + ": " + x.message;
    try {
      const s = JSON.stringify(x, bigints);
      return s === undefined ? String(x) : s;
    } catch (_e) {
      return String(x);
    }
  };
  const line = (...a) => log(a.map(show).join(" "));
  g.console = Object.freeze({ log: line, info: line, warn: line, error: line, debug: line });

  const answer = (v) => {
    if (v === undefined) return "";
    if (typeof v === "string") return v;
    try {
      const s = JSON.stringify(v, bigints, 2);
      return s === undefined ? String(v) : s;
    } catch (_e) {
      return String(v);
    }
  };
  g.__done = (v) => settle(true, answer(v), "");
  g.__fail = (e) =>
    settle(false, e instanceof Error ? e.name + ": " + e.message : "thrown: " + show(e), e && e.stack ? String(e.stack) : "");

  const freeze = (o) => {
    for (const k of Object.keys(o)) {
      if (o[k] && typeof o[k] === "object") freeze(o[k]);
    }
    return Object.freeze(o);
  };
  // One method per operation name; a dotted name ("fixes.set") makes a nested object.
  const build = (ops, method) => {
    const o = {};
    for (const op of ops) {
      const parts = op.split(".");
      let at = o;
      for (const p of parts.slice(0, -1)) at = at[p] || (at[p] = {});
      at[parts[parts.length - 1]] = method(op);
    }
    return o;
  };
  const session = (name) => {
    const s = build(SESSION_OPS, (op) => (...args) => call("session", [name, op, args]));
    s.name = name;
    return freeze(s);
  };
  const live = (name) => {
    const l = build(LIVE_OPS, (op) => (...args) => call("live", [name, op, args]));
    l.name = name;
    return freeze(l);
  };

  g.qa = freeze({
    session(name, opts) {
      call("qa.open", [name, opts || {}]);
      return session(name);
    },
    sessions: () => call("qa.sessions", []),
    close: (name) => call("qa.close", [name]),
    live(name, opts) {
      const n = name || "live";
      call("live.open", [n, opts || {}]);
      return live(n);
    },
    record(name, steps, opts) {
      const list = steps && typeof steps.journal === "function" ? steps.journal() : steps;
      return call("qa.record", [name, list, opts || {}]);
    },
  });
  g.game = session(DEFAULT_SESSION);
  g.ids = freeze(IDS);
})();
