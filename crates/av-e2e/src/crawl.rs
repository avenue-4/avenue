//! A UI crawler: a depth-limited search over the visible enabled buttons of the city view,
//! clicking each like a player, undoing it, and recording what it reached.
//!
//! The Rust port of the rewrite's crawler (`tests/crawler/src/{search,tree,report}.rs` of the
//! archived rewrite), adapted to the in-process kernel: one booted game, no process per path, so
//! the "base state" is restored by Esc, a second click on the same button (menus toggle), or as
//! the last resort by leaving the city and loading it again (`Game::load_city_from_data`).
//!
//! Children of a state. A click on every visible, enabled button that is new against the state
//! before the last action (every button at depth 0), restricted to the window tree of the city
//! view; for a click that made a new tool current: a click, a drag and a right click on the map
//! (`TOOL_ACTIONS` of the original crawler: map:L:0:0, mapdrag, map:R:0:0) and Esc.
//!
//! A path that panics ends the child; the report is written after every action, so the log shows
//! the last click before the panic (`actions.log`: `attempt` without `done`). A modal window that
//! nothing ends fails through the kernel's modal watchdog the same way; `SC4E2E_CRAWL_MODAL`
//! (hex ids) names buttons known to open a dialog: they are clicked with an Esc scheduled behind
//! the click, so the dialog closes itself. `SC4E2E_CRAWL_RESUME=1` skips what an earlier run did
//! and the click that killed it (listed as `crashed` in the report).
//!
//! Environment: `SC4E2E_CRAWL_DEPTH` (default 2), `SC4E2E_CRAWL_CAP` (actions, default 80),
//! `SC4E2E_CRAWL_SKIP` (hex ids never clicked), `SC4E2E_CRAWL_MODAL`, `SC4E2E_CRAWL_RESUME`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use av_test::ui::Row;

use crate::game::Game;
use crate::input::Script;

/// What a crawl covers and where it writes.
#[derive(Clone, Debug)]
pub struct Options {
    pub depth: usize,
    pub cap: usize,
    pub skip: BTreeSet<u32>,
    pub modal_buttons: BTreeSet<u32>,
    /// Buttons tried before the others of their level, in this order (the rest keep chain order):
    /// a capped crawl spends its budget where a player's path to the tools starts.
    pub first: Vec<u32>,
    pub resume: bool,
    pub out: PathBuf,
    /// The city the crawl restarts from: (region, file in GameData/Regions/<region>, city name).
    pub base: (String, String, String),
}

fn hex_set(var: &str) -> BTreeSet<u32> {
    std::env::var(var)
        .unwrap_or_default()
        .split(',')
        .filter_map(|t| u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok())
        .collect()
}

impl Options {
    pub fn from_env(base: (&str, &str, &str)) -> Options {
        let num = |k: &str, d: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        Options {
            depth: num("SC4E2E_CRAWL_DEPTH", 2),
            cap: num("SC4E2E_CRAWL_CAP", 80),
            skip: hex_set("SC4E2E_CRAWL_SKIP"),
            // Known: 0x8a8f410c (My Sim panel) opens the modal 0x6a243d9e, found by this crawl.
            modal_buttons: hex_set("SC4E2E_CRAWL_MODAL").into_iter().chain([0x8a8f_410c]).collect(),
            first: Vec::new(),
            resume: std::env::var("SC4E2E_CRAWL_RESUME").is_ok_and(|v| v == "1"),
            out: crate::child::out_dir("crawl"),
            base: (base.0.to_string(), base.1.to_string(), base.2.to_string()),
        }
    }
}

/// The state the search compares: the tool and every window chain with its enabled flag.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Snapshot {
    pub tool: Option<String>,
    pub wins: BTreeSet<(Vec<u32>, bool)>,
}

fn snapshot() -> Snapshot {
    Snapshot {
        tool: av_test::lua::current_tool(),
        wins: av_test::ui::rows().into_iter().map(|r| (r.chain, r.enabled)).collect(),
    }
}

fn chain_text(c: &[u32]) -> String {
    c.iter().map(|i| format!("0x{i:08x}")).collect::<Vec<_>>().join("/")
}

/// What one click did.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// The tree and the tool stayed as they were.
    NoChange,
    /// `n` windows appeared (and the tool is as given when it changed).
    Opened { windows: usize, tool: Option<String> },
    /// The click was refused (covered, outside a modal, not visible).
    Refused(String),
    /// The click left the city (the region screen is up).
    LeftCity,
}

/// What the crawl reached.
#[derive(Default, Debug)]
pub struct Report {
    /// Window id -> (kind, times seen across the states).
    pub windows: BTreeMap<u32, (&'static str, usize)>,
    /// Button chain -> outcome of its click.
    pub buttons: BTreeMap<String, Outcome>,
    pub tools: BTreeSet<String>,
    pub actions: usize,
    pub resets: usize,
    pub unrestored: usize,
    pub crashed: Vec<String>,
}

impl Report {
    fn see(&mut self, rows: &[Row]) {
        for r in rows {
            let e = self.windows.entry(r.id).or_insert((r.kind, 0));
            e.1 += 1;
        }
    }

    pub fn text(&self) -> String {
        let buttons_seen = self.windows.values().filter(|(k, _)| *k == "btn").count();
        let mut s = format!(
            "# av-e2e crawl\n\nactions {}  resets {}  unrestored {}\nwindows reached {} ({} buttons)  buttons clicked {}  tools reached {}\n",
            self.actions,
            self.resets,
            self.unrestored,
            self.windows.len(),
            buttons_seen,
            self.buttons.len(),
            self.tools.len()
        );
        s.push_str("\n## tools\n");
        for t in &self.tools {
            s.push_str(&format!("- {t}\n"));
        }
        if !self.crashed.is_empty() {
            s.push_str("\n## crashed (the click was the last action of a dead run)\n");
            for c in &self.crashed {
                s.push_str(&format!("- {c}\n"));
            }
        }
        s.push_str("\n## buttons\n");
        for (b, o) in &self.buttons {
            s.push_str(&format!("- {b}: {o:?}\n"));
        }
        s
    }
}

struct Crawler<'a> {
    g: &'a Game,
    o: Options,
    r: Report,
    seen: BTreeSet<Snapshot>,
    generation: u32,
    log: std::fs::File,
    done: BTreeSet<String>,
}

/// Runs the crawl from the open base city (paused) and writes `report.md`, `windows.txt` and
/// `actions.log` under `opts.out`. Err: a state the crawl could not restore even by reloading,
/// or an invariant broken by a click.
pub fn crawl(g: &Game, opts: Options) -> Result<Report, String> {
    let _ = std::fs::create_dir_all(&opts.out);
    let log_path = opts.out.join("actions.log");
    let mut done = BTreeSet::new();
    let mut crashed = Vec::new();
    if opts.resume
        && let Ok(old) = std::fs::read_to_string(&log_path)
    {
        let mut open: Option<String> = None;
        for l in old.lines() {
            if let Some(c) = l.strip_prefix("attempt ") {
                open = Some(c.to_string());
            } else if let Some(c) = l.strip_prefix("done ") {
                done.insert(c.split(' ').next().unwrap_or("").to_string());
                open = None;
            }
        }
        if let Some(c) = open {
            done.insert(c.clone());
            crashed.push(c);
        }
    }
    let log = OpenOptions::new()
        .create(true)
        .append(opts.resume)
        .truncate(!opts.resume)
        .write(true)
        .open(&log_path)
        .map_err(|e| format!("{}: {e}", log_path.display()))?;
    let mut c = Crawler {
        g,
        o: opts,
        r: Report { crashed, ..Default::default() },
        seen: BTreeSet::new(),
        generation: 0,
        log,
        done,
    };
    let r = c.run();
    c.write_report();
    r?;
    Ok(c.r)
}

impl Crawler<'_> {
    fn run(&mut self) -> Result<(), String> {
        let base = snapshot();
        self.r.see(&av_test::ui::rows());
        self.explore(0, &BTreeSet::new(), &base)?;
        self.g.check_state()
    }

    fn write_report(&self) {
        let _ = std::fs::write(self.o.out.join("report.md"), self.r.text());
        let mut w = String::new();
        for (id, (kind, n)) in &self.r.windows {
            w.push_str(&format!("0x{id:08x} {kind} seen={n}\n"));
        }
        let _ = std::fs::write(self.o.out.join("windows.txt"), w);
    }

    fn logline(&mut self, l: &str) {
        let _ = writeln!(self.log, "{l}");
        let _ = self.log.flush();
    }

    /// The new enabled buttons of the current tree (against `old`), in chain order.
    fn candidates(&self, old: &BTreeSet<(Vec<u32>, bool)>) -> Vec<Vec<u32>> {
        let mut v: Vec<Vec<u32>> = av_test::ui::rows()
            .into_iter()
            .filter(|r| r.kind == "btn" && r.enabled && !old.contains(&(r.chain.clone(), r.enabled)))
            .filter(|r| !self.o.skip.contains(&r.id))
            .map(|r| r.chain)
            .collect();
        v.sort();
        v.dedup();
        let rank =
            |c: &Vec<u32>| c.last().and_then(|id| self.o.first.iter().position(|f| f == id)).unwrap_or(usize::MAX);
        v.sort_by_key(rank);
        v
    }

    fn explore(&mut self, depth: usize, old: &BTreeSet<(Vec<u32>, bool)>, entry: &Snapshot) -> Result<(), String> {
        let mut gen_at_entry = self.generation;
        for chain in self.candidates(old) {
            if self.generation != gen_at_entry {
                // A reload invalidated this level's state; the top level carries on with the
                // base city again (its buttons are the same), deeper levels end.
                if depth > 0 {
                    return Ok(());
                }
                gen_at_entry = self.generation;
            }
            if self.r.actions >= self.o.cap {
                return Ok(());
            }
            let key = chain_text(&chain);
            if self.done.contains(&key) || !self.g.visible(&key) {
                continue;
            }
            let id = *chain.last().expect("a chain has an id");
            let before = snapshot();
            self.r.actions += 1;
            self.logline(&format!("attempt {key}"));
            // Any click may open a dialog whose loop runs inside the click's frame (the known ones
            // in `modal_buttons`, e.g. My Sim 0x8a8f410c -> pick-sim 0x6a243d9e from a posted
            // message): every click carries a script that closes a modal on top, a no-op otherwise.
            let script = if self.o.modal_buttons.contains(&id) {
                Script::new().wait(10).key("esc").wait(10).close_any_modal()
            } else {
                Script::new().wait(10).close_any_modal()
            };
            let click = self.g.tap_then(&key, &script);
            let outcome = match click {
                Err(e) => Outcome::Refused(e.lines().next().unwrap_or("").to_string()),
                Ok(()) if !self.g.in_city() => Outcome::LeftCity,
                Ok(()) => {
                    let after = snapshot();
                    let rows = av_test::ui::rows();
                    self.r.see(&rows);
                    let new_tool = after.tool.is_some() && after.tool != before.tool;
                    if let Some(t) = &after.tool {
                        self.r.tools.insert(t.clone());
                    }
                    let opened = after.wins.difference(&before.wins).count();
                    if opened == 0 && after.tool == before.tool {
                        Outcome::NoChange
                    } else {
                        Outcome::Opened { windows: opened, tool: new_tool.then(|| after.tool.clone()).flatten() }
                    }
                }
            };
            self.logline(&format!("done {key} {outcome:?}"));
            self.done.insert(key.clone());
            self.r.buttons.insert(key.clone(), outcome.clone());
            self.write_report();
            match outcome {
                Outcome::LeftCity => {
                    self.reset()?;
                    continue;
                }
                Outcome::Opened { tool: Some(_), .. } if depth < self.o.depth => self.use_tool()?,
                Outcome::Opened { tool: None, .. } => self.pick_from_catalog()?,
                _ => {}
            }
            let after = snapshot();
            if depth + 1 < self.o.depth && after != before && self.seen.insert(after.clone()) {
                self.explore(depth + 1, &before.wins, &before)?;
            }
            if self.generation != gen_at_entry {
                if depth > 0 {
                    return Ok(());
                }
                gen_at_entry = self.generation;
                continue;
            }
            self.restore(&before, &key, entry)?;
            if self.r.actions.is_multiple_of(10) {
                self.g.check_state()?;
            }
        }
        Ok(())
    }

    /// Tests a new tool (`TOOL_ACTIONS`) by performing a click, a drag and a right click on the map around the view's centre, then pressing Esc.
    /// A click that opens a catalog: the menus' item lists are drawn rows, not buttons, so the row under the cursor is what gets picked. The first enabled row on screen is clicked, as a player would pick an item, once per catalog item, and the tool it makes current is used on the map.
    fn pick_from_catalog(&mut self) -> Result<(), String> {
        let Some(it) = self.g.catalog().into_iter().find(|c| c.enabled && c.point.is_some()) else { return Ok(()) };
        let key = format!("catalog 0x{:08x}/0x{:08x}", it.view, it.id);
        if !self.done.insert(key.clone()) || self.r.actions >= self.o.cap {
            return Ok(());
        }
        let (x, y) = it.point.expect("filtered above");
        let before = snapshot();
        self.r.actions += 1;
        self.logline(&format!("attempt {key} ({})", it.name));
        av_test::ui::schedule(av_test::ui::item_click_ops(x, y))?;
        self.g.frames(5);
        let after = snapshot();
        if let Some(t) = &after.tool {
            self.r.tools.insert(t.clone());
        }
        let tool = after.tool.clone().filter(|_| after.tool != before.tool);
        self.logline(&format!("done {key} tool {tool:?}"));
        if tool.is_some() {
            self.use_tool()?;
        }
        Ok(())
    }

    fn use_tool(&mut self) -> Result<(), String> {
        let Ok((w, h)) = self.g.city_size() else { return Ok(()) };
        let Ok((cx, cz)) = av_test::ui::map_center(w, h) else { return Ok(()) };
        let (cx, cz) = (cx as i32, cz as i32);
        let try_all = || -> Result<(), String> {
            self.g.map_click(cx, cz, av_test::ui::Btn::Left)?;
            self.g.map_drag((cx - 3, cz), (cx + 3, cz))?;
            self.g.map_click(cx, cz, av_test::ui::Btn::Right)
        };
        // A refused map action (a window over the cell) is not a finding; a panic is.
        if let Err(e) = try_all() {
            let l = e.lines().next().unwrap_or("").to_string();
            self.logline(&format!("tool-map-refused {l}"));
        }
        self.r.actions += 1;
        Ok(())
    }

    /// Back to `target`: Esc, then the same button again (menus toggle), then reload the city.
    fn restore(&mut self, target: &Snapshot, key: &str, entry: &Snapshot) -> Result<(), String> {
        for attempt in 0..3 {
            if snapshot() == *target {
                return Ok(());
            }
            match attempt {
                0 => {
                    let _ = self.g.cancel();
                }
                1 if self.g.visible(key) => {
                    let _ = self.g.tap_path(key);
                }
                _ => {}
            }
            if !self.g.in_city() {
                return self.reset();
            }
        }
        if snapshot() == *target {
            return Ok(());
        }
        self.r.unrestored += 1;
        let now = snapshot();
        let extra: Vec<String> = now
            .wins
            .difference(&target.wins)
            .take(6)
            .map(|(c, e)| format!("+{}{}", chain_text(c), if *e { "" } else { "(off)" }))
            .collect();
        let gone: Vec<String> = target
            .wins
            .difference(&now.wins)
            .take(6)
            .map(|(c, e)| format!("-{}{}", chain_text(c), if *e { "" } else { "(off)" }))
            .collect();
        self.logline(&format!(
            "unrestored after {key}; reloading (entry state had {} windows); tool {:?} -> {:?}; {} {}",
            entry.wins.len(),
            target.tool,
            now.tool,
            extra.join(" "),
            gone.join(" ")
        ));
        self.reset()
    }

    fn reset(&mut self) -> Result<(), String> {
        self.r.resets += 1;
        self.generation += 1;
        let (region, file, city) = self.o.base.clone();
        self.logline("reset: leaving the city and loading the base again");
        self.g.load_city_from_data(&region, &file, &city)?;
        self.r.see(&av_test::ui::rows());
        Ok(())
    }
}
