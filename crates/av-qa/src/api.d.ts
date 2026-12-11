// av-qa: the API of an `execute` script (TypeScript; types are stripped, not checked). Avenue is the Rust port of
// SimCity 4 Deluxe. The script runs in a sandbox: no fs, network, timers, require or import; only these globals and
// the language. Its answer is what it returns (or its last expression statement), as JSON; console.log lines come
// before it. Every call is synchronous (await is allowed and harmless). A failed call throws an Error whose message
// says why; the error report names the script line.
//
// Workflow: reproduce the bug in a session (game.*), look at the state (reads, dump, snapshot, uiTree, shot),
// fix the code, rebuild the host (qa.session(name, {build: "always"}) or close and reopen), check again, then turn
// the reproduction into a test: game.expect(...) the right behaviour, and qa.record(name, game) writes
// crates/av-e2e/tests/qa_<name>.rs.

/** The session named by the call's `session` argument (default "default"): a headless game (av_e2e::Game) in its
 *  own process, started on first use and kept between calls until qa.close or its idle timeout. */
declare const game: Session;
declare const qa: Qa;
/** The window and catalog ids of crates/av-e2e/src/ids.rs: tab, speed, establish, tool, zone, lot, budget,
 *  plus menus and nets: the names Menu / Net take. */
declare const ids: Record<string, any>;
declare const console: { log(...values: unknown[]): void };

interface Qa {
  /** Opens (or returns) a session; options apply when it starts. A different `host` than the running one's is an error. */
  session(name: string, opts?: SessionOptions): Session;
  /** The running sessions and live games. */
  sessions(): { name: string; kind: "session" | "live"; pid: number; binary: string; log: string; idleSeconds?: number }[];
  /** Ends a session or live game (kills only processes av-qa started). True if one ran. */
  close(name: string): boolean;
  /** A hidden, muted windowed game (avenue with AVENUE_QA_SOCKET), for what only the real window shows. */
  live(name?: string, opts?: LiveOptions): Live;
  /** Writes crates/av-e2e/tests/qa_<name>.rs replaying the steps (a Session uses its journal()) with each expect as
   *  an assertion, and registers it in tests/it.rs. `run: true` also runs it (release, the e2e queue). */
  record(name: string, steps: Session | Step[], opts?: {
    run?: boolean; overwrite?: boolean; behaviour?: string; why?: string; repo?: string; targetDir?: string }): {
    file: string; test: string; command: string; ran?: { ok: boolean; output: string } };
}

interface SessionOptions {
  /** The cargo target dir whose host binary runs the session (default: av-qa's own). */
  targetDir?: string;
  /** Or the host binary itself. */
  host?: string;
  /** The checkout the host is built from and whose fixtures/tests are used (default: found from the cwd). */
  repo?: string;
  /** The build profile of the host: "release" or "debug" (default: the one av-qa was built with). */
  profile?: "release" | "debug";
  /** "auto" (default): build when the binary is missing or older than the sources; "always"; "never". */
  build?: "auto" | "always" | "never";
  /** Minutes without a call before the session ends itself (default 30). */
  idleMinutes?: number;
  /** false: wall-clock mode (SC4TEST_WALLCLOCK); default true, the deterministic mode every e2e test runs in. */
  deterministic?: boolean;
}

type Button = "left" | "right" | "middle";
type Cell = [x: number, z: number];
type Point = [x: number, y: number];
type Menu = "Roads" | "Highways" | "Rail" | "Transit" | "Air" | "Sea" | "ZoneR" | "ZoneC" | "ZoneI" | "Power" | "Water" |
  "Garbage" | "Police" | "Fire" | "Health" | "Education" | "Parks" | "Landmarks" | "Rewards" | "Trees" | "Raise" |
  "Lower" | "Level" | "Bulldoze";
type Net = "Road" | "OneWayRoad" | "Avenue" | "Street" | "GroundHighway" | "Highway" | "Rail" | "Monorail" |
  "LightRail" | "Subway" | "PowerLine" | "Pipe";
type Zone = "None" | "ResLow" | "ResMedium" | "ResHigh" | "ComLow" | "ComMedium" | "ComHigh" | "Agriculture" |
  "IndMedium" | "IndHigh" | "Military" | "Airport" | "Seaport" | "Spaceport" | "Landfill" | "Plopped";
type Read = "funds" | "population" | "date" | "year" | "month" | "day" | "dayNumber" | "currentTool" | "modal" |
  "inCity" | "paused" | "established" | "cityName" | "speed" | "zone" | "visible" | "invariants" | "dump" | "snapshot";
type Cmp = "==" | "!=" | "<" | "<=" | ">" | ">=";
interface RunStats { frames: number; wallMs: number; days: number }
interface SimDate { year: number; month: number; day: number; dayNumber: number }
interface Window { depth: number; id: number; kind: string; enabled: boolean; rect: [x: number, y: number, w: number, h: number]; chain: number[]; text: string }
/** A journal entry: one call that changed the game, or an expect with what it found. */
interface Step { op: string; args: unknown[]; pass?: boolean; actual?: string }

interface Session {
  readonly name: string;
  info(): { name: string; pid: number; host: string; deterministic: boolean; inCity: boolean; city: string | null; frames: number };

  // Cities. A session starts on the region screen.
  /** A new, empty, founded city on a fresh tile. */
  newCity(name?: string): void;
  /** scenarios/fixtures/<fixture>.sc4 (or a .sc4 path in the repo). The E2E-Big-City fixtures need no place. */
  loadFixture(fixture: string, place?: { region?: string; file?: string; city?: string }): void;
  /** A city that ships in GameData/Regions. */
  loadCityFromData(region: string, file: string, city: string): void;
  /** A ready city (av-e2e Template): flatEmpty, basic (a small grown town), traffic (a bigger grid). */
  template(name: "flatEmpty" | "basic" | "traffic"): void;

  // Input, as a player: the game's own input queue.
  /** A window by id (number) or target path ("0x2988bc85" or "a/b/c", see ids). */
  tap(target: number | string): void;
  /** The button whose caption has this text. */
  tapText(text: string): void;
  click(x: number, y: number, button?: Button): void;
  hover(x: number, y: number): void;
  drag(from: Point, to: Point, opts?: { button?: Button; steps?: number }): void;
  /** "Alt+R", "Escape", "Ctrl+S"... */
  key(spec: string): void;
  typeText(text: string): void;
  /** Click on a map cell (the camera is moved to show it). */
  mapClick(x: number, z: number, button?: Button): void;
  /** Drag the current tool over these cells. */
  dragCells(cells: Cell[]): void;
  showCells(x1: number, z1: number, x2: number, z2: number): void;
  openMenu(menu: Menu): void;
  /** A catalog item of a menu (see ids.zone / ids.lot: [menu, item]). */
  pick(menu: Menu, item: number): void;
  pickNet(net: Net): void;
  pickTool(menu: Menu, tool: string): void;
  /** Escape the current tool / dialog. */
  cancel(): void;

  // Time. A session's city starts paused only if you pause it.
  pause(): void;
  resume(): void;
  /** 0 slow, 1 medium, 2 fast (each also resumes). */
  setSpeed(speed: 0 | 1 | 2): void;
  runDays(days: number): RunStats;
  runMonths(months: number): RunStats;
  frames(count: number): void;

  // Reads.
  date(): SimDate;
  funds(): number;
  population(): number;
  currentTool(): string | null;
  /** The id of the modal dialog up, if any. */
  modal(): number | null;
  paused(): boolean;
  speed(): number | null;
  inCity(): boolean;
  cityName(): string | null;
  established(): boolean;
  zoneAt(x: number, z: number): Zone | string;
  /** The visible windows (with their caption text). */
  windows(): Window[];
  /** The window tree as text. */
  uiTree(): string;
  /** The open menu's catalog. */
  catalog(): { view: number; index: number; id: number; itemType: number; enabled: boolean; name: string; point: Point | null }[];
  /** The city dump (lines "kind key fields..."), optionally only records whose kind is listed. */
  dump(kinds?: string[]): string[];
  /** The dump with every cell. */
  dumpCells(kinds?: string[]): string[];
  /** Every area of the city as JSON (sim, budget, ordinances, power, water, pollution, services, lots, traffic,
   *  neighbors, terrain, disasters, mayor); with a dotted path ("budget.funds", "lots.lots.0") only that value. */
  snapshot(path?: string): any;
  /** The lots in a cell rectangle (default: the whole city). */
  lots(area?: [x1: number, z1: number, x2: number, z2: number]): any[];
  /** The city's invariants (av-e2e check_invariants); ok, or the problems. */
  checkInvariants(): { ok: boolean; problems?: string };
  /** Saves, reloads and compares the city dumps (av-e2e check_save_reload). */
  checkSaveReload(): { ok: boolean; problems?: string };
  /** A PNG of the null-GPU frame (UI only, no 3D); default path in the session folder. Returns the path. */
  shot(path?: string): string;

  // Saves.
  /** Saves the city and keeps a numbered copy (save-1.sc4, save-2.sc4...); returns its path. */
  save(): string;
  /** Saves, leaves to the region and opens the city again. */
  reload(): void;
  /** Canonical record-by-record differences between two saves (default: the last save() and the city saved now). */
  saveDiff(a?: string, b?: string): string[];

  // Setup: direct placement (no UI), for preconditions.
  placeZone(zone: Zone, x1: number, z1: number, x2: number, z2: number): void;
  placeNetwork(net: Net, x1: number, z1: number, x2: number, z2: number): void;
  placeLot(lotId: number, x: number, z: number, facing?: 0 | 1 | 2 | 3): void;
  demolish(x1: number, z1: number, x2: number, z2: number): void;
  flatten(x1: number, z1: number, x2: number, z2: number, height: number): void;
  setFunds(funds: number): void;
  /** A game command line (the cheat box's commands, e.g. "SimSpeedPause"). */
  command(line: string): void;

  /** The mods the game found (an isolated mods folder per session). */
  mods: {
    list(): { id: string; name: string; version: string; enabled: boolean; trusted: boolean; status: string }[];
    enable(id: string, on?: boolean): void;
    setting(id: string, key: string, value: boolean | number | string): void;
  };

  /** Checks a value now and journals it, so qa.record turns it into an assertion. `path`: see Read
   *  (zone "x,z", visible <target>, dump <record key>, snapshot <dotted path>). */
  expect(read: Read, cmp: Cmp, value: unknown, path?: string): { pass: boolean; actual: string };
  /** The calls that changed the game since the session started (or clearJournal), and the expects. */
  journal(): Step[];
  clearJournal(): void;
}

interface LiveOptions {
  targetDir?: string;
  /** The avenue binary (default <targetDir>/<profile>/avenue). Build it with `tools/sc4 build -p avenue --release`. */
  app?: string;
  /** The build profile of the default app: "release" or "debug" (default: the one av-qa was built with). */
  profile?: "release" | "debug";
  /** Enter this city of the region at start (AVENUE_ENTER_CITY). */
  enterCity?: number;
  idleMinutes?: number;
}

/** A hidden live game. Coordinates are the game's logical screen pixels, the same as a screenshot's. */
interface Live {
  readonly name: string;
  ping(): { mode: "boot" | "region" | "city"; fps: number; frame: number };
  listCities(): { index: number; name: string; established: boolean }[];
  enterCity(city: number | string): void;
  waitFrames(count: number): void;
  /** The frame as the window shows it (3D, UI, mod overlays), to a PNG; returns its path. */
  screenshot(path?: string): string;
  click(x: number, y: number, button?: "left" | "right"): void;
  drag(from: Point, to: Point, opts?: { button?: "left" | "right"; steps?: number }): void;
  key(spec: string): void;
  zoom(delta: number): void;
  /** 1 (farthest) to 6. */
  zoomTo(level: number): void;
  pan(dx: number, dy: number): void;
  rotate(dir: "cw" | "ccw"): void;
  inspectUi(): any[];
  inspectCity(): any;
  /** Quits the game (as qa.close). */
  stop(): void;
}
