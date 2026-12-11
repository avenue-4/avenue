//! Player input: taps on windows by id or caption, keys, drags, clicks and drags on map cells,
//! the build menus and their catalogs.
//!
//! Everything goes through `av_test::ui` (the kernel's fake OS): a scheduled `Op` becomes the
//! canvas events of a real winit event (`av_win::winit_input::WinitInput`), so the window manager
//! does the hit test, the capture, the message routing and the view input controls. Nothing here
//! calls a handler. Targets are windows by id (`0xa/0xb/0xc` also names ancestors), never
//! pixels; a target outside an open modal window or covered at its centre is refused, as a
//! player could not click it.

use av_test::ui::{self, Btn, Op, Row};

use crate::game::Game;
use crate::ids::{self, Menu, Net};

/// Input for a dialog a click is about to open. A dialog's loop runs inside the frame that handled
/// the click, so its input must be scheduled with the click; `wait` counts pump turns (one per
/// frame) after the previous event.
#[derive(Clone, Debug, Default)]
pub struct Script {
    ops: Vec<(u64, Op)>,
    gap: u64,
}

impl Script {
    pub fn new() -> Script {
        Script::default()
    }

    /// Lets `turns` pump turns pass before the next event.
    pub fn wait(mut self, turns: u64) -> Script {
        self.gap += turns;
        self
    }

    fn push_ops(&mut self, ops: Vec<(u64, Op)>) {
        for (i, (g, op)) in ops.into_iter().enumerate() {
            let g = if i == 0 { g + std::mem::take(&mut self.gap) } else { g };
            self.ops.push((g, op));
        }
    }

    /// A key chord (`"enter"`, `"esc"`, `"tab"`, `"ctrl+s"`, ...; `ui::key_ops`).
    pub fn key(mut self, spec: &str) -> Script {
        let ops = ui::key_ops(spec).unwrap_or_else(|e| panic!("Script::key({spec:?}): {e}"));
        self.push_ops(ops);
        self
    }

    /// Typed text: letters (upper case with shift), digits, space, `.` and `-`.
    pub fn text(mut self, s: &str) -> Script {
        let ops = text_ops(s).unwrap_or_else(|e| panic!("Script::text({s:?}): {e}"));
        self.push_ops(ops);
        self
    }

    /// A left click at a screen point (the dialog's window position must be known).
    pub fn click_at(mut self, x: i32, y: i32) -> Script {
        self.push_ops(ui::click_ops(x, y, Btn::Left));
        self
    }

    /// A left click on the window `target` (`id` or `a/b/id`), found when the click runs: a
    /// button of the dialog the scheduling click opens.
    pub fn tap(mut self, target: &str) -> Script {
        let t = ui::parse_target(target).unwrap_or_else(|e| panic!("Script::tap({target:?}): {e}"));
        self.push_ops(vec![(0, Op::MoveTo(t)), (1, Op::Button(Btn::Left, true)), (1, Op::Button(Btn::Left, false))]);
        self
    }

    /// Closes whatever modal window is on top at that turn, if any (`ui::Op::EscIfModal`, then
    /// `CloseModal`: a Cancel/Close/No/OK/Done button, at last any button); a no-op without a modal.
    /// For clicks that may or may not open a dialog (the crawler).
    pub fn close_any_modal(mut self) -> Script {
        self.push_ops(vec![(0, Op::EscIfModal)]);
        self.gap += 10;
        self.push_ops(vec![(0, Op::CloseModal { any: false })]);
        self.gap += 10;
        self.push_ops(vec![(0, Op::CloseModal { any: true })]);
        self
    }

    pub fn ops(&self) -> Vec<(u64, Op)> {
        self.ops.clone()
    }
}

/// The key events that type `s`.
pub fn text_ops(s: &str) -> Result<Vec<(u64, Op)>, String> {
    let mut out = Vec::new();
    for c in s.chars() {
        let spec = match c {
            'a'..='z' | '0'..='9' => c.to_string(),
            'A'..='Z' => format!("shift+{}", c.to_ascii_lowercase()),
            ' ' => "space".to_string(),
            '.' => "period".to_string(),
            '-' => "minus".to_string(),
            o => return Err(format!("no key for {o:?}")),
        };
        out.extend(ui::key_ops(&spec)?);
    }
    Ok(out)
}

/// `cell x,z at SX,SY is covered by ...` -> (SX, SY).
fn covered_point(e: &str) -> Option<(i32, i32)> {
    let rest = e.split_once(" at ")?.1;
    let pt = rest.split_once(" is covered")?.0;
    let (x, y) = pt.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

impl Game {
    // ------------------------------------------------------------------------------------
    // The window tree.

    /// The first visible window (front-most in walk order) named by `target` (`id` or `a/b/id`).
    pub fn find_window(&self, target: &str) -> Option<Row> {
        let t = ui::parse_target(target).ok()?;
        let rows = ui::rows();
        ui::find(&rows, &t).cloned()
    }

    pub fn visible(&self, target: &str) -> bool {
        self.find_window(target).is_some()
    }

    /// Visible windows of one kind (`btn`, `edit`, `text`, `list`, ...: `ui::KINDS`).
    pub fn windows_of_kind(&self, kind: &str) -> Vec<Row> {
        ui::rows().into_iter().filter(|r| r.kind == kind).collect()
    }

    /// The caption of a window (what a player reads on it).
    pub fn caption(&self, row: &Row) -> String {
        row.win.as_ref().map(|w| w.get_caption()).unwrap_or_default()
    }

    /// Visible windows whose caption contains `text` (case-insensitive), front-most first.
    pub fn windows_with_text(&self, text: &str) -> Vec<Row> {
        let needle = text.to_lowercase();
        ui::rows().into_iter().filter(|r| self.caption(r).to_lowercase().contains(&needle)).collect()
    }

    // ------------------------------------------------------------------------------------
    // Windows.

    /// Queues raw input (see `av_test::ui::schedule`).
    pub fn schedule(&self, ops: Vec<(u64, Op)>) -> Result<(), String> {
        ui::schedule(ops)
    }

    /// A left click on the centre of window `id`, then the input and a few frames to settle.
    pub fn tap(&self, id: u32) -> Result<(), String> {
        self.tap_path(&format!("0x{id:08x}"))
    }

    /// `tap` for a target `a/b/c` naming ancestors too.
    pub fn tap_path(&self, target: &str) -> Result<(), String> {
        self.tap_path_then(target, Btn::Left, &Script::new())
    }

    pub fn tap_right(&self, target: &str) -> Result<(), String> {
        self.tap_path_then(target, Btn::Right, &Script::new())
    }

    /// A click on `target` followed by `script`'s input for the dialog the click opens.
    pub fn tap_then(&self, target: &str, script: &Script) -> Result<(), String> {
        self.tap_path_then(target, Btn::Left, script)
    }

    fn tap_path_then(&self, target: &str, b: Btn, script: &Script) -> Result<(), String> {
        let t = ui::parse_target(target)?;
        let (x, y) = match ui::clickable_centre(&t) {
            Ok(p) => p,
            Err(e) => return self.err(format!("tap {target}: {e}")),
        };
        self.note(format!(
            "tap {target} at {x},{y} ({b:?}){}",
            if script.ops.is_empty() { "" } else { " + modal script" }
        ));
        let mut ops = ui::click_ops(x, y, b);
        ops.extend(script.ops());
        ui::schedule(ops)?;
        self.settle(6)?;
        Ok(())
    }

    /// A tap on the first visible enabled window (buttons first) whose caption contains `text`.
    pub fn tap_text(&self, text: &str) -> Result<(), String> {
        let mut found = self.windows_with_text(text);
        found.sort_by_key(|r| (r.kind != "btn", !r.enabled));
        let Some(row) = found.into_iter().find(|r| r.enabled) else {
            return self.err(format!("no visible enabled window with the text {text:?}"));
        };
        let chain = row.chain.iter().map(|i| format!("0x{i:08x}")).collect::<Vec<_>>().join("/");
        self.tap_path(&chain)
    }

    /// A left click at a screen point.
    pub fn click_at(&self, x: i32, y: i32) -> Result<(), String> {
        self.note(format!("click_at {x},{y}"));
        ui::schedule(ui::click_ops(x, y, Btn::Left))?;
        self.settle(6)?;
        Ok(())
    }

    /// Moves the cursor (a hover) and lets the windows under it react.
    pub fn hover(&self, x: i32, y: i32) -> Result<(), String> {
        ui::schedule([(0, Op::Move(x, y))])?;
        self.settle(2)?;
        Ok(())
    }

    // ------------------------------------------------------------------------------------
    // Keys and drags.

    /// A key chord: `"esc"`, `"enter"`, `"ctrl+s"`, `"f1"`, `"delete"`, ...
    pub fn key(&self, spec: &str) -> Result<(), String> {
        self.note(format!("key {spec}"));
        ui::schedule(ui::key_ops(spec)?)?;
        self.settle(4)?;
        Ok(())
    }

    /// Typed text (focus must be on an edit).
    pub fn type_text(&self, s: &str) -> Result<(), String> {
        self.note(format!("type {s:?}"));
        ui::schedule(text_ops(s)?)?;
        self.settle(4)?;
        Ok(())
    }

    /// A drag between two screen points with `steps` moves.
    pub fn drag(&self, from: (i32, i32), to: (i32, i32), b: Btn, steps: u32) -> Result<(), String> {
        self.note(format!("drag {from:?} -> {to:?} ({b:?})"));
        ui::schedule(ui::drag_ops(from, to, b, steps))?;
        self.settle(8)?;
        Ok(())
    }

    // ------------------------------------------------------------------------------------
    // The map.

    /// The screen point of cell (x, z)'s centre, as a player could point at it: a cell covered by
    /// a window that follows the cursor (a catalog callout, the cost tip) gets the cursor moved
    /// onto it first; a cell off the view zooms out (the `ZoomOut` command), a few times.
    pub fn cell_point(&self, x: i32, z: i32) -> Result<(i32, i32), String> {
        let mut last = String::new();
        for attempt in 0..6 {
            match ui::cell_to_screen(x as f64, z as f64) {
                Ok(p) => return Ok(p),
                Err(e) => {
                    last = e.clone();
                    if attempt < 2
                        && let Some((sx, sy)) = covered_point(&e)
                    {
                        ui::schedule([(0, Op::Move(sx, sy))])?;
                        self.settle(2)?;
                    } else {
                        self.k.exec("ZoomOut");
                        self.frames(3);
                    }
                }
            }
        }
        self.err(format!("cell {x},{z} cannot be pointed at: {last}"))
    }

    /// Pans the view to the middle of a box of cells, as a minimap click does, and zooms out until both corners are on screen.
    pub fn show_cells(&self, x1: i32, z1: i32, x2: i32, z2: i32) -> Result<(), String> {
        self.note(format!("show_cells {x1},{z1} .. {x2},{z2}"));
        let (cx, cz) = ((x1 + x2) / 2, (z1 + z2) / 2);
        let r = self.k.exec(&format!("SetViewTarget \"cell\" {cx} {cz}"));
        if r.status != 0 {
            self.k.exec(&format!("SetViewTarget cell {cx} {cz}"));
        }
        self.frames(2);
        self.cell_point(x1, z1)?;
        self.cell_point(x2, z2)?;
        Ok(())
    }

    /// A click on cell (x, z).
    pub fn map_click(&self, x: i32, z: i32, b: Btn) -> Result<(), String> {
        let (px, py) = self.cell_point(x, z)?;
        self.note(format!("map_click {x},{z} at {px},{py} ({b:?})"));
        ui::schedule([(0, Op::Move(px, py)), (1, Op::Move(px, py))])?;
        ui::schedule(ui::click_ops(px, py, b))?;
        self.settle(6)?;
        Ok(())
    }

    /// A drag from cell `a` to cell `b` with the left button (the network tools lay a road; the
    /// zone tools paint a box).
    pub fn map_drag(&self, a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
        self.drag_cells(&[a, b])
    }

    /// A left-button drag through the centres of `cells` in order: the press on the first, the
    /// cursor through each of the others (two moves per leg), the release on the last.
    pub fn drag_cells(&self, cells: &[(i32, i32)]) -> Result<(), String> {
        self.drag_cells_then(cells, &Script::new())
    }

    /// [`Game::drag_cells`] plus `script` for a dialog the release opens (a bridge's, a cost
    /// confirmation): the script's first event comes after the release.
    pub fn drag_cells_then(&self, cells: &[(i32, i32)], script: &Script) -> Result<(), String> {
        if cells.len() < 2 {
            return self.err("drag_cells needs at least two cells");
        }
        let mut pts = Vec::new();
        for &(x, z) in cells {
            pts.push(self.cell_point(x, z)?);
        }
        self.note(format!("drag_cells {cells:?}"));
        let mut ops = vec![(0, Op::Move(pts[0].0, pts[0].1)), (2, Op::Button(Btn::Left, true))];
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            for s in 1..=2 {
                let t = s as f64 / 2.0;
                let x = a.0 + ((b.0 - a.0) as f64 * t).round() as i32;
                let y = a.1 + ((b.1 - a.1) as f64 * t).round() as i32;
                ops.push((1, Op::Move(x, y)));
            }
        }
        ops.push((1, Op::Button(Btn::Left, false)));
        ops.extend(script.ops());
        ui::schedule(ops)?;
        self.settle(8)?;
        Ok(())
    }

    // ------------------------------------------------------------------------------------
    // Menus and catalogs.

    /// Clicks the steps of `route` from the deepest one already on screen (a menu button toggles
    /// its menu, so a second click on an open one would close it; the deepest visible step is
    /// clicked, as `ui_route_open` does).
    fn open_route(&self, route: &[String]) -> Result<(), String> {
        let n = route.len();
        let mut k = n;
        while k >= 1 && !self.visible(&route[k - 1]) {
            k -= 1;
        }
        if k == 0 {
            return self.err(format!("no step of the route is on screen (first {})", route[0]));
        }
        for step in &route[k - 1..] {
            if !self.visible(step) {
                return self.err(format!("route step {step} is not on screen after the clicks before it"));
            }
            self.tap_path(step)?;
            self.frames(3);
        }
        Ok(())
    }

    /// Opens a build menu. Its catalog is shown, or for a tool button its tool becomes current.
    pub fn open_menu(&self, menu: Menu) -> Result<(), String> {
        self.note(format!("open_menu {menu:?}"));
        self.open_route(&menu.route())
    }

    /// The items of the visible catalog views.
    pub fn catalog(&self) -> Vec<ui::CatalogItem> {
        ui::catalog_items()
    }

    /// Picks catalog item `item` of `menu` the way a player would: opens the menu if the item is not on screen, scrolls its row into view, and clicks the row.
    pub fn pick(&self, menu: Menu, item: u32) -> Result<(), String> {
        self.note(format!("pick {menu:?} 0x{item:08x}"));
        let has = |g: &Game| g.catalog().into_iter().any(|c| c.id == item);
        if !has(self) {
            self.open_menu(menu)?;
            if !has(self) {
                return self.err(format!("{menu:?}: item 0x{item:08x} is not in the catalog the route shows"));
            }
        }
        let it = self.catalog().into_iter().find(|c| c.id == item).expect("checked above");
        if !it.enabled {
            return self.err(format!("{menu:?}: item 0x{item:08x} ({}) is disabled", it.name));
        }
        if it.point.is_none() {
            let (_, ops) = ui::scroll_item_ops(item)?;
            ui::schedule(ops)?;
            self.settle(3)?;
        }
        let (x, y) = match ui::catalog_item_point(item) {
            Ok(p) => p,
            Err(e) => return self.err(format!("{menu:?}: item 0x{item:08x}: {e}")),
        };
        ui::schedule(ui::item_click_ops(x, y))?;
        self.settle(5)?;
        Ok(())
    }

    /// `pick` for a `(menu, item)` pair of `ids::zone` / `ids::lot`.
    pub fn pick_item(&self, it: (Menu, u32)) -> Result<(), String> {
        self.pick(it.0, it.1)
    }

    /// Picks a network tool and waits for the network tool to be the current input control.
    pub fn pick_net(&self, net: Net) -> Result<(), String> {
        self.pick(net.menu(), net.item())?;
        self.wait_until(&format!("the network tool after picking {}", net.name()), 30, |g| {
            g.current_tool().as_deref() == Some(ids::tool::NETWORK)
        })
    }

    /// A tool button without a catalog (the terrain brushes, the bulldozer) and the tool class it
    /// makes current.
    pub fn pick_tool_button(&self, menu: Menu, tool: &str) -> Result<(), String> {
        if self.current_tool().as_deref() == Some(tool) {
            return Ok(());
        }
        self.open_menu(menu)?;
        self.wait_until(&format!("tool {tool} after {menu:?}"), 30, |g| g.current_tool().as_deref() == Some(tool))
    }

    /// Escape: drops the current tool or closes the dialog on top.
    pub fn cancel(&self) -> Result<(), String> {
        self.key("esc")
    }
}
