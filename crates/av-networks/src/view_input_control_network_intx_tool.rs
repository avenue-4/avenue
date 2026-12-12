//! Input control for the intersection tool: Home/End/Tab change the rule, and the outline `local_tile_outline` shows where it goes. Base: `::av_lib::view_input_control`.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::view_input_control::{LocalGridHelper, ViewInputControl};
use av_iface::*;
use framework::cast::*;

use crate::intersection_tool::{ConcreteIntersectionTool, INTERSECTION_STRING_GROUP, IntersectionTool, piece_rotation};

/// Looks up the intersection tool of a network manager.
type ToolOf<'a> = dyn Fn(&Rc<dyn NetworkManagerInterface>) -> Rc<dyn IntersectionTool> + 'a;

/// Cursor id set on init (`-1998124170`).
pub const CURSOR_ID_INTX_TOOL: u32 = 0x88e7_0b76;
/// Shutdown/OnMouseExit: ClearCursorText(0xea282ca4) da vista 3D.
pub const CURSOR_TEXT_ID: u32 = 0xea28_2ca4;
/// Sound played on a mouse-up click (`-1436366379`).
pub const SOUND_ID_INTX_CLICK: u32 = 0xaa62_c9d5;
/// Mouse-down sound when no rule is currently placeable (`0x495a6d86`).
pub const SOUND_ID_INTX_DOWN: u32 = 0x495a_6d86;
/// Sound played after an intersection is inserted (`0xea5ec59f`).
pub const SOUND_ID_INTX_PLACED: u32 = 0xea5e_c59f;
/// Writes `1.0e10` into the stored cursor point so the next mouse move counts as changed and refreshes.
pub const FORCE_REFRESH_X: f32 = 1.0e10;
/// Teclas de `OnKeyDown`: Esc, Home, End, Tab.
pub const VK_ESCAPE: u32 = 27;
pub const VK_HOME: u32 = 36;
pub const VK_END: u32 = 35;
pub const VK_TAB: u32 = 9;

/// Cell offsets tried in order when searching for a placeable rule around the cursor.
pub const K_SEARCH_PATTERN: [(i32, i32); 5] = [(0, 0), (1, 0), (0, -1), (-1, 0), (0, 1)];
/// Per-axis threshold for treating the cursor point as moved.
pub const MOVE_EPSILON: f32 = 1.0e-4;
/// Point-to-cell scale (1/16).
pub const CELL_SCALE: f32 = 0.0625;
/// Cursor shown while a rule can be placed (`0x417ee36b`).
pub const CURSOR_ID_INTX_PLACEABLE: u32 = 0x417e_e36b;
/// Cursor text shown when the placement string fails to load.
pub const PLACEMENT_STRING_MISSING: &str = "## Intersection placement string missing ##";
/// Suffix appended to the preview effect's name when no rule can be placed.
pub const PREVIEW_INVALID_SUFFIX: &str = "_red";

/// Floor of `v` for values that fit in an `i32`, without a float-to-int conversion: adds the 12582912.0 bias to `v - 0.5` so the rounded value lands in the low mantissa bits, then corrects by one when that value plus one equals `v`.
pub fn floor_to_int(v: f32) -> i32 {
    let bits = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let n = bits.wrapping_sub(0x4b40_0000);
    let m = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if v == m.to_f32_lossy() { m } else { n }
}

/// The identity 3x3 matrix.
fn identity3() -> Matrix3 {
    let e = |x, y, z| Vector3 { x, y, z };
    Matrix3 { rows: [e(1.0, 0.0, 0.0), e(0.0, 1.0, 0.0), e(0.0, 0.0, 1.0)] }
}

/// Flushes the graphics canvas's input message queue at the end of mouse move so queued input is consumed. The port reaches the canvas through the window manager, which calls the same canvas, because the graphics-system interface here has no canvas accessor. With no window manager, nothing happens.
fn flush_input_message_queue() {
    if let Some(wm) = av_win::services::wm() {
        wm.flush_input_message_queue();
    }
}

/// ViewInputControlNetworkIntxTool (sizeof 0xe8).
pub struct ViewInputControlNetworkIntxTool {
    pub base: ViewInputControl,
    /// The terrain view (with `AddRef`).
    pub terrain_view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// Plain-data state, see [`IntxToolState`].
    pub(crate) st: RefCell<IntxToolState>,
    /// The effect "`local_tile_outline`".
    pub tile_outline: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The preview effect.
    pub preview_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The local grid helper.
    pub grid: LocalGridHelper,
    /// A string.
    pub str_90: RefCell<EngineString>,
    /// A string (the name of the preview model).
    pub str_b8: RefCell<EngineString>,
}

/// Plain-data state of [`ViewInputControlNetworkIntxTool`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct IntxToolState {
    /// The width of a cell.
    pub(crate) cell_width: f32,
    /// The last position (-1.0 at the start).
    pub(crate) last_pos: [f32; 3],
    /// The rule that `OnMouseMove` settled on (the first one tried that fit, or the one placed);
    /// here the rule's key in sIntersectionRules (one node per key, so pointer equality is key
    /// equality). Null is `None`.
    pub(crate) last_rule: Option<u32>,
    /// The current intersection rule.
    pub(crate) rule_id: u32,
    /// The cell (x, z) under the cursor (`OnMouseDownL` reads it; `OnMouseMove` writes it).
    pub(crate) cell_x: i32,
    pub(crate) cell_z: i32,
    /// The cost that `OnMouseDownL` withdraws (a 64-bit integer).
    pub(crate) cost_88: i64,
    #[allow(dead_code)] // reserved slot: initialised, never read
    pub(crate) fb0: u32,
    #[allow(dead_code)] // reserved slot: initialised, never read
    pub(crate) fd8: u32,
    /// `OnMouseMove` found a placeable rule (`OnMouseDownL` places it).
    pub(crate) can_place: bool,
    /// Cleared by `OnMouseMove` before each highway intersection insert; nobody reads it.
    pub(crate) flag_e1: bool,
    /// This exists only in Avenue: the Tab key-downs received since the last Tab key-up (or another key-down), the
    /// press's delivery count handed to the `IntersectionTabStep` decision. Not in the original game.
    pub(crate) tab_downs: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<IntxToolState>();
};

impl ViewInputControlNetworkIntxTool {
    #[inline]
    pub(crate) fn cell_width_get(&self) -> f32 {
        self.st.borrow().cell_width
    }
    #[inline]
    pub(crate) fn cell_width_set(&self, v: f32) {
        self.st.borrow_mut().cell_width = v;
    }
    #[inline]
    pub(crate) fn last_pos_get(&self) -> [f32; 3] {
        self.st.borrow().last_pos
    }
    #[inline]
    pub(crate) fn last_pos_set(&self, v: [f32; 3]) {
        self.st.borrow_mut().last_pos = v;
    }
    #[inline]
    pub(crate) fn last_rule_get(&self) -> Option<u32> {
        self.st.borrow().last_rule
    }
    #[inline]
    pub(crate) fn last_rule_set(&self, v: Option<u32>) {
        self.st.borrow_mut().last_rule = v;
    }
    #[inline]
    pub fn rule_id_get(&self) -> u32 {
        self.st.borrow().rule_id
    }
    #[inline]
    pub(crate) fn rule_id_set(&self, v: u32) {
        self.st.borrow_mut().rule_id = v;
    }
    #[inline]
    pub(crate) fn cell_x_get(&self) -> i32 {
        self.st.borrow().cell_x
    }
    #[inline]
    pub(crate) fn cell_x_set(&self, v: i32) {
        self.st.borrow_mut().cell_x = v;
    }
    #[inline]
    pub(crate) fn cell_z_get(&self) -> i32 {
        self.st.borrow().cell_z
    }
    #[inline]
    pub(crate) fn cell_z_set(&self, v: i32) {
        self.st.borrow_mut().cell_z = v;
    }
    #[inline]
    pub(crate) fn cost_88_get(&self) -> i64 {
        self.st.borrow().cost_88
    }
    #[inline]
    pub(crate) fn cost_88_set(&self, v: i64) {
        self.st.borrow_mut().cost_88 = v;
    }
    #[inline]
    pub(crate) fn can_place_get(&self) -> bool {
        self.st.borrow().can_place
    }
    #[inline]
    pub(crate) fn can_place_set(&self, v: bool) {
        self.st.borrow_mut().can_place = v;
    }
    #[inline]
    pub(crate) fn flag_e1_set(&self, v: bool) {
        self.st.borrow_mut().flag_e1 = v;
    }
    /// Counts a key-down: a Tab one adds one to the Tab key-downs of the press, any other key starts again at 0.
    /// Returns the count after it.
    pub(crate) fn count_tab_down(&self, vkey: u32) -> u32 {
        let mut st = self.st.borrow_mut();
        st.tab_downs = if vkey == VK_TAB { st.tab_downs.saturating_add(1) } else { 0 };
        st.tab_downs
    }
}

/// The rule a rule key-down (Home, End, Tab, Shift+Tab) moves to, or `None` when the press is taken without a step.
/// The game's answer is the `neighbour` rule (or `rule` with none); it is folded through the [`framework::extension::decide::Site::IntersectionTabStep`] decision with
/// `(tab_count, rule, key, 0)`. An answer that keeps the rule where the game would move it takes the press without a
/// step; an answer that is no rule id keeps the game's.
#[must_use]
pub fn fold_rule_key_step(tab_count: u32, rule: u32, vkey: u32, neighbour: Option<u32>) -> Option<u32> {
    use framework::extension::decide::{Site, decide};
    let game = neighbour.unwrap_or(rule);
    let args = [i64::from(tab_count), i64::from(rule), i64::from(vkey), 0];
    let chosen = u32::try_from(decide(Site::IntersectionTabStep, args, i64::from(game))).unwrap_or(game);
    if chosen == rule && game != rule { None } else { Some(chosen) }
}

fn view3d(base: &ViewInputControl) -> Rc<dyn View3DWinInterface> {
    base.view3d.borrow().clone().expect("cSC4ViewInputControl+0x28 (vista 3D)")
}

impl ViewInputControlNetworkIntxTool {
    /// Creates the tool with the given initial rule; the position starts at -1.0 and the other fields are zeroed.
    pub fn new(rule_id: u32) -> Rc<Self> {
        Rc::new(Self {
            base: ViewInputControl::new(),
            terrain_view: RefCell::new(None),
            st: RefCell::new(IntxToolState {
                cell_width: 0.0,
                last_pos: [-1.0; 3],
                last_rule: None,
                rule_id: rule_id,
                cell_x: 0,
                cell_z: 0,
                cost_88: 0,
                fb0: 0,
                fd8: 0,
                can_place: false,
                flag_e1: false,
                tab_downs: 0,
            }),

            tile_outline: RefCell::new(None),
            preview_effect: RefCell::new(None),
            grid: LocalGridHelper::new(),
            str_90: RefCell::new(EngineString::new()),
            str_b8: RefCell::new(EngineString::new()),
        })
    }

    /// `ViewInputControlNetworkIntxTool` has no `OnKeyUp` of its own (its vtable slot is the
    /// base ViewInputControl's); the port resets the Tab key-down count, then calls the base.
    pub fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        if vkey == VK_TAB {
            self.st.borrow_mut().tab_downs = 0;
        }
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }

    /// Destructor: nothing to free here, so the drop is a no-op.
    pub fn drop_d1(&mut self) {}

    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.cursor_id.set(CURSOR_ID_INTX_TOOL);
        let ok = self.base.init();
        if let Some(t) = ctx().try_terrain() {
            self.cell_width_set(t.cell_width());
            *self.terrain_view.borrow_mut() = t.get_view();
        }
        self.grid.init();
        if self.tile_outline.borrow().is_none() {
            let em = ctx().effects_manager();
            let mut fx = None;
            em.create_visual_effect_by_name("local_tile_outline", &mut fx);
            *self.tile_outline.borrow_mut() = fx;
        }
        self.base.initialized.set(true);
        ok
    }

    /// Stops and releases the preview effect and clears `str_b8` (Shutdown, `OnMouseExit`).
    fn drop_preview(&self) {
        let fx = self.preview_effect.borrow().clone();
        if let Some(fx) = fx {
            fx.stop(VisualEffectTransitionType::default());
            self.preview_effect.borrow_mut().take();
            *self.str_b8.borrow_mut() = EngineString::new();
        }
    }

    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.base.initialized.set(false);
        // A Tab key-up the tool no longer sees must not carry its count into the next press.
        self.st.borrow_mut().tab_downs = 0;
        let v = view3d(&self.base);
        v.clear_cursor_text(CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        self.grid.shutdown();
        self.terrain_view.borrow_mut().take();
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx {
            if fx.is_started() {
                fx.stop(VisualEffectTransitionType::default());
            }
            self.tile_outline.borrow_mut().take();
        }
        self.drop_preview();
        self.base.shutdown()
    }

    /// Outside the top, nothing happens. Esc ends the tool. Home, End and Tab (Shift+Tab) swap the rule for its neighbour in the intersection rule table and redo [`Self::on_mouse_move`] at the cursor position.
    /// The [`fold_rule_key_step`] decision may take a key-down (a repeated Tab of one press, for one) without a step.
    pub fn on_key_down(&self, this: *const u8, vkey: u32, modifiers: u32) -> bool {
        if !self.base.is_on_top(this) {
            return false;
        }
        let tab_count = self.count_tab_down(vkey);
        let rule = self.rule_id_get();
        let neighbour = match vkey {
            VK_ESCAPE => {
                self.base.end_input();
                return true;
            }
            VK_HOME => intersection_rule_neighbor(rule, 0x1a0),
            VK_TAB if modifiers & 1 == 0 => intersection_rule_neighbor(rule, 0x1ac),
            VK_TAB => intersection_rule_neighbor(rule, 0x1a8),
            VK_END => intersection_rule_neighbor(rule, 0x1a4),
            _ => return false,
        };
        let Some(next) = fold_rule_key_step(tab_count, rule, vkey, neighbour) else { return true };
        self.rule_id_set(next);
        let (x, z) = cursor_position(&*view3d(&self.base));
        self.last_pos_set([FORCE_REFRESH_X, self.last_pos_get()[1], self.last_pos_get()[2]]);
        self.on_mouse_move(x, z, 0);
        true
    }

    /// Tracks the cursor's terrain point. The terrain is picked at (x, z) into a copy of the stored point; a hit snaps x and z to the cell centre, computed in double as `floor(p / w) * w + 0.5 * w`.
    /// Moved means any axis differs from the stored point by 1e-4 or more, or is NaN. The point is always stored back.
    /// No hit, or capture is active: the preview is stopped and dropped with its effect name cleared, the outline is stopped if started (not null-checked), and the grid is hidden.
    /// A hit, not capturing, and moved: [`Self::update_at`].
    /// Always last: flushes the input queue ([`flush_input_message_queue`]) and returns false.
    pub fn on_mouse_move(&self, x: i32, z: i32, _modifiers: u32) -> bool {
        self.on_mouse_move_with(x, z, &|nm: &Rc<dyn NetworkManagerInterface>| {
            let any = nm
                .get_network_tool(NetworkManager_eNetworkType(2), false)
                .expect("GetNetworkTool(2, false) (not tested for null)");
            Rc::new(ConcreteIntersectionTool::from_tool(any)) as Rc<dyn IntersectionTool>
        })
    }

    /// [`Self::on_mouse_move`] with the source of the highway tool (`GetNetworkTool(2, false)`).
    pub fn on_mouse_move_with(&self, x: i32, z: i32, tool_of: &ToolOf<'_>) -> bool {
        let v = view3d(&self.base);
        let mut pos = self.last_pos_get();
        let hit = v.pick_terrain(x, z, &mut pos, false);
        if hit {
            let w = f64::from(self.cell_width_get());
            pos[0] = ((f64::from(pos[0]) / w).floor() * w + 0.5 * w).to_f32_lossy();
            pos[2] = ((f64::from(pos[2]) / w).floor() * w + 0.5 * w).to_f32_lossy();
        }
        let last = self.last_pos_get();
        let abs = |d: f32| if d < 0.0 { -d } else { d };
        let differs = |a: f32, b: f32| !(MOVE_EPSILON > abs(a - b));
        let changed = differs(pos[0], last[0]) || differs(pos[1], last[1]) || differs(pos[2], last[2]);
        self.last_pos_set(pos);
        if hit && !::av_iface::ViewInputControlInterface::am_capturing(self) {
            if changed {
                self.update_at(&*v, pos, tool_of);
            }
        } else {
            self.drop_preview();
            let fx = self.tile_outline.borrow().clone().expect("+0x58 local_tile_outline (not tested for null)");
            if fx.is_started() {
                fx.stop(VisualEffectTransitionType(0));
            }
            self.grid.show_effect(false);
        }
        flush_input_message_queue();
        false
    }

    /// Shows the grid helper at the point unless the terrain view already shows its grid. The outline gets a source transform (counter 2, kind 1 when the cell width is 1.0 else 3, identity, the point, scale = width) and is started if stopped.
    /// The cell is [`floor_to_int`] of the point divided by 16. The placement flag is cleared and the current rule is set to none.
    /// When the city's cell counts and the highway tool are available, each of the five search offsets walks the rule ring from the stored rule, following the end links and writing back until it returns to the start. A rule whose origin-shifted cell is within bounds is reset, auto-completed, its flag cleared, and tried with an isolated highway intersection insert (not committed). If placed: the cost is recorded, the current rule becomes this rule, the flag is set to 1, the cell is the shifted one, and the search ends. If not placed: when the current rule is this rule and a failure reason exists, its failure string is fetched; a none current rule takes this rule. Reset after each try; shut down at the end.
    /// Found: the cursor text is the placement string (or the missing-string fallback), the cursor is set to the placeable one, and the cost indicator is set. Not found: the cost indicator is cleared, the failure string (if any) is shown as cursor text, otherwise the cursor text is cleared; the cursor is set to the default tool cursor.
    /// If available funds are below the cost (signed comparison), the flag is cleared. Then the preview is shown for the found rule or, if not found, for the current rule with the cell moved back by its origin ([`Self::show_preview`]).
    fn update_at(&self, v: &dyn View3DWinInterface, pos: [f32; 3], tool_of: &ToolOf<'_>) {
        self.grid.set_position(&Vector3 { x: pos[0], y: pos[1], z: pos[2] });
        let tv = self.terrain_view.borrow().clone().expect("+0x40 terrain view (not tested for null)");
        self.grid.show_effect(!tv.get_display_grid_flag());
        let outline = self.tile_outline.borrow().clone();
        if let Some(fx) = outline {
            let w = self.cell_width_get();
            let t = Transform {
                generation: 2,
                flags: if w == 1.0 { 1 } else { 3 },
                rot: identity3(),
                trans_scale: [pos[0], pos[1], pos[2], w],
            };
            fx.set_source_transform(&t);
            if !fx.is_started() {
                fx.start(VisualEffectTransitionType(0));
            }
        }
        let cx = floor_to_int(pos[0] * CELL_SCALE);
        let cz = floor_to_int(pos[2] * CELL_SCALE);
        self.cell_x_set(cx);
        self.cell_z_set(cz);
        let orig = self.rule_id_get();
        let mut failure = EngineString::new();
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (not tested for null)");
        self.can_place_set(false);
        self.last_rule_set(None);
        let city = ctx().city();
        let (w, h) = (city.cell_count_x().cast_unsigned(), city.cell_count_z().cast_unsigned());
        let tool = tool_of(&nm);
        tool.init();
        // rbx/r15: the node the last find gave (null when the rule is missing).
        let mut cur: Option<u32> = None;
        'search: for &(dx, dz) in &K_SEARCH_PATTERN {
            let (tx, tz) = (dx.wrapping_add(cx), dz.wrapping_add(cz));
            let mut rule = orig;
            // Unlike the original game, which walks the End ring until it comes back to `rule_id`
            // with no bound, a ring that never returns there (a link missing from the intersection
            // rules table leaves the rule unchanged) spins forever; here the walk is capped at one
            // lap of the table, which every well-formed ring finishes within.
            let mut budget = crate::network_tool::with_s_intersection_rules(|m| m.len()) + 1;
            loop {
                let fit = crate::network_tool::with_s_intersection_rules(|m| {
                    m.get(&rule).map(|r| {
                        let (ox, oz) = (tx.wrapping_sub(r.point_100.x), tz.wrapping_sub(r.point_100.y));
                        (ox, oz, r.is_within_bounds(ox, oz, w, h))
                    })
                });
                cur = fit.map(|_| rule);
                if let Some((ox, oz, true)) = fit {
                    tool.reset();
                    tool.rule_do_auto_complete(rule, ox, oz);
                    self.flag_e1_set(false);
                    let ok = tool.insert_isolated_highway_intersection(ox, oz, self.rule_id_get(), false);
                    if ok {
                        self.cost_88_set(i64::from(tool.get_cost_of_solution()));
                        self.last_rule_set(Some(rule));
                    } else {
                        let reason = tool.failure_reason();
                        if reason != 0 && self.last_rule_get() == Some(rule) {
                            tool.get_failure_reason_string(reason.cast_signed(), &mut failure);
                        }
                        if self.last_rule_get().is_none() {
                            self.last_rule_set(Some(rule));
                        }
                    }
                    tool.reset();
                    if ok {
                        self.can_place_set(true);
                        self.cell_x_set(ox);
                        self.cell_z_set(oz);
                        break 'search;
                    }
                }
                let r78 = self.rule_id_get();
                let next =
                    crate::network_tool::with_s_intersection_rules(|m| m.get(&r78).map(|r| r.ring_next)).unwrap_or(r78);
                self.rule_id_set(next);
                budget -= 1;
                if next == orig || next == r78 || budget == 0 {
                    break;
                }
                rule = next;
            }
        }
        tool.shutdown();
        drop(tool);

        if self.can_place_get() {
            let key = cur.expect("+0xe0 set with the found rule");
            let fd4 = crate::network_tool::with_s_intersection_rules(|m| m.get(&key).map(|r| r.value_d4))
                .expect("sIntersectionRules node");
            {
                let mut s = self.str_90.borrow_mut();
                if !::av_lib::sl_string::load_string(&mut s, INTERSECTION_STRING_GROUP, fd4, None) {
                    *s = EngineString::from_str(PLACEMENT_STRING_MISSING);
                }
            }
            ::av_iface::ViewInputControlInterface::set_cursor_by_id(self, CURSOR_ID_INTX_PLACEABLE);
            let text = EngineString::from_str(self.str_90.borrow().as_str());
            v.set_cursor_text(CURSOR_TEXT_ID, 0, None, Some(&text), View3DWin_CursorTextIcon(0));
            v.set_cost_indicator(self.cost_88_get().trunc::<u32>());
        } else {
            v.clear_cost_indicator(false);
            if failure.as_str().is_empty() {
                v.clear_cursor_text(CURSOR_TEXT_ID);
            } else {
                *self.str_90.borrow_mut() = EngineString::from_str(failure.as_str());
                let text = EngineString::from_str(self.str_90.borrow().as_str());
                v.set_cursor_text(CURSOR_TEXT_ID, 0, None, Some(&text), View3DWin_CursorTextIcon(0));
            }
            ::av_iface::ViewInputControlInterface::set_cursor_by_id(self, CURSOR_ID_INTX_TOOL);
        }

        let budget = city.get_budget_simulator().expect("spCity->GetBudgetSimulator() (not tested for null)");
        let preview_rule = if budget.get_total_funds() < self.cost_88_get() {
            self.can_place_set(false);
            self.shifted_last_rule()
        } else if self.can_place_get() {
            cur
        } else {
            self.shifted_last_rule()
        };
        if let Some(r) = preview_rule {
            self.show_preview(r);
        }
    }

    /// The rule used for the preview; when a rule is set, the cell is moved back by its origin.
    fn shifted_last_rule(&self) -> Option<u32> {
        let r = self.last_rule_get()?;
        let o = crate::network_tool::with_s_intersection_rules(|m| m.get(&r).map(|r| r.point_100))
            .expect("+0x70 is a node of sIntersectionRules");
        self.cell_x_set(self.cell_x_get().wrapping_sub(o.x));
        self.cell_z_set(self.cell_z_get().wrapping_sub(o.y));
        Some(r)
    }

    /// Does nothing without pieces or an effect name. The first piece's point is the cell centre ((cell + 0.5) * 16) plus the piece offset in x, and z likewise. If it is below zero or beyond the terrain's cell count times 16 on either axis, the preview is dropped. Otherwise the height comes from the terrain altitude. The effect name gets `_red` appended when no rule is placeable. A name different from the current effect's name drops the old effect and creates the new one; on success the name is stored and the effect started. The effect is then transformed to (counter 2, kind 5, piece rotation, (x, y + 0.5, z), scale 1).
    fn show_preview(&self, rule: u32) {
        let (piece, name) = crate::network_tool::with_s_intersection_rules(|m| {
            let r = m.get(&rule).expect("sIntersectionRules node");
            (r.pieces.first().copied(), r.name_bytes.clone())
        });
        let Some(piece) = piece else { return };
        if name.is_empty() {
            return;
        }
        let px = (self.cell_x_get().to_f32_lossy() + 0.5) * 16.0 + piece.offset_x;
        if 0.0 > px {
            self.drop_preview();
            return;
        }
        let pz = (self.cell_z_get().to_f32_lossy() + 0.5) * 16.0 + piece.offset_y;
        if 0.0 > pz {
            self.drop_preview();
            return;
        }
        let t = ctx().terrain();
        if px > t.cell_count_x().wrapping_shl(4).to_f32_lossy() || pz > t.cell_count_z().wrapping_shl(4).to_f32_lossy()
        {
            self.drop_preview();
            return;
        }
        let y = t.get_altitude(px, pz);
        let mut name = String::from_utf8_lossy(&name).into_owned();
        if !self.can_place_get() {
            name.push_str(PREVIEW_INVALID_SUFFIX);
        }
        if name != self.str_b8.borrow().as_str() {
            self.drop_preview();
            let em = ctx().effects_manager();
            let mut fx = None;
            let ok = em.create_visual_effect_by_name(&name, &mut fx);
            *self.preview_effect.borrow_mut() = fx;
            if ok {
                *self.str_b8.borrow_mut() = EngineString::from_str(&name);
                let fx = self.preview_effect.borrow().clone().expect("CreateVisualEffect true without an effect");
                fx.start(VisualEffectTransitionType(0));
            }
        }
        let fx = self.preview_effect.borrow().clone();
        if let Some(fx) = fx {
            let tr = Transform {
                generation: 2,
                flags: 5,
                rot: piece_rotation(piece.rotation, piece.flipped != 0),
                trans_scale: [px, y + 0.5, pz, 1.0],
            };
            fx.set_effect_transform(&tr);
        }
    }

    /// Releases the capture, turns the outline back on and, if the click played no sound, plays `0xaa62c9d5`.
    pub fn on_mouse_up_l(&self, _x: i32, _z: i32, _modifiers: u32) -> bool {
        self.base.release_capture();
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx
            && !fx.is_started()
        {
            fx.start(VisualEffectTransitionType::default());
        }
        if !self.can_place_get()
            && let Some(ss) = ctx().try_ss()
        {
            play_ui_sound(&*ss, SOUND_ID_INTX_CLICK);
        }
        self.can_place_set(false);
        false
    }

    /// Captures the mouse and turns the outline on. Without a placeable rule, plays the mouse-down sound `0x495a6d86`. With one: gets the tool of network 2 from the network manager, initialises and resets it, looks up the rule in the intersection table, auto-completes at the cell with that tool, inserts an isolated highway intersection at the cell (committed), then resets and shuts the tool down. Finally withdraws the cost from city funds and plays `0xea5ec59f`. If the sound service is missing, returns before the sound. Always false.
    pub fn on_mouse_down_l(&self, _x: i32, _z: i32, _modifiers: u32) -> bool {
        self.base.set_capture();
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx
            && fx.is_started()
        {
            fx.stop(VisualEffectTransitionType::default());
        }
        let sound = if self.can_place_get() {
            let tool = intx_network_tool();
            tool.init();
            tool.reset();
            let rule = self.rule_id_get();
            let (x, z) = (self.cell_x_get(), self.cell_z_get());
            int_rule_do_auto_complete(rule, x, z, &tool);
            insert_isolated_highway_intersection(&tool, x, z, rule, true);
            tool.reset();
            tool.shutdown();
            let city = ctx().city();
            let budget = city.get_budget_simulator().expect("spCity->GetBudgetSimulator()");
            budget.withdraw_funds(self.cost_88_get());
            SOUND_ID_INTX_PLACED
        } else {
            SOUND_ID_INTX_DOWN
        };
        if let Some(ss) = ctx().try_ss() {
            play_ui_sound(&*ss, sound);
        }
        false
    }

    pub fn on_mouse_exit(&self) -> bool {
        self.base.release_capture();
        let fx = self.tile_outline.borrow().clone();
        if let Some(fx) = fx
            && fx.is_started()
        {
            fx.stop(VisualEffectTransitionType::default());
        }
        self.drop_preview();
        self.grid.show_effect(false);
        let v = view3d(&self.base);
        v.clear_cursor_text(CURSOR_TEXT_ID);
        v.clear_cost_indicator(false);
        true
    }
}

/// Gets the network tool from the network manager, with no null check in the original. The network
/// manager hands it over as `Rc<dyn NetworkToolInterface>` in a `dyn Any`; the network tool type in
/// `network_tool.rs` is a COM object.
fn intx_network_tool() -> Rc<dyn NetworkToolInterface> {
    let city = ctx().city();
    let nm = city.get_network_manager().expect("SL::NetworkManager()");
    nm.get_network_tool(NetworkManager_eNetworkType(2), false).expect("GetNetworkTool(2, false)")
}

/// Finds the rule in the intersection table and runs its auto-complete at the cell with the given tool. The lookup result is not checked for a missing rule. The tool is passed as the concrete `NetworkToolClass` type.
fn int_rule_do_auto_complete(rule: u32, x: i32, z: i32, tool: &Rc<dyn NetworkToolInterface>) {
    let class = crate::network_tool::tool_class_of(tool).expect("a network tool of this crate");
    let concrete = class.tool_base();
    crate::network_tool::with_s_intersection_rules(|rules| {
        rules
            .get(&rule)
            .expect("sIntersectionRules.find (the original uses the null node)")
            .do_auto_complete(x, z, concrete);
    });
}

/// Inserts an isolated highway intersection for the rule at the cell, on the concrete `NetworkToolClass` tool. The caller in [`Self::on_mouse_down_l`] does not read the result.
fn insert_isolated_highway_intersection(tool: &Rc<dyn NetworkToolInterface>, x: i32, z: i32, rule: u32, b: bool) {
    let class = crate::network_tool::tool_class_of(tool).expect("a network tool of this crate");
    class.tool_base().insert_isolated_highway_intersection(x, z, rule, b);
}

/// Finds the rule in the intersection table and reads the u32 at the given offset from its node. The rule starts 0x18 into the node, so offsets 0x1a0, 0x1a4, 0x1a8 and 0x1ac are the ring links for Home, End, Shift+Tab and Tab. Returns None if the rule is not found, leaving the rule unchanged.
fn intersection_rule_neighbor(rule: u32, off: u32) -> Option<u32> {
    crate::network_tool::with_s_intersection_rules(|rules| {
        rules.get(&rule).map(|r| match off {
            0x1a0 => r.ring_prev,
            0x1a4 => r.ring_next,
            0x1a8 => r.prev_ring_link,
            0x1ac => r.prev_ring_back_link,
            _ => unreachable!("OnKeyDown only reads +0x1a0..+0x1ac"),
        })
    })
}

/// Gets the cursor position within the view: the view's window, its window manager, and the cursor's position relative to that window. The manager is the global window manager, which every window returns.
fn cursor_position(v: &dyn View3DWinInterface) -> (i32, i32) {
    let win = v.as_igz_win().expect("cSC4View3DWin::AsIGZWin");
    let wm = av_win::services::wm().expect("cIGZWin::GetWindowManager");
    wm.get_cursor_relative_position(&win)
}

/// `spSS->AddRef(); spSS->(slot 10)(1, id, 0, 0, 0); spSS->Release()`: slot 10 of SndSysInterface through
/// `ToolUISoundSystem` in `network_tool_ui.rs` (what the installed `SL::spSS` answers).
fn play_ui_sound(ss: &dyn av_iface::sl::SndSysInterface, id: u32) {
    // Posts sound event `id` (type 1) to the sound system.
    ss.post_event_data(1, id, 0, 0, 0);
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlNetworkIntxTool {
    // Does not override query-interface. The base answers for the unknown and view-input-control interfaces, both returning `this`.
    framework::interfaces! { ViewInputControlNetworkIntxTool {
        dyn ::av_iface::Object,
        dyn ::av_iface::ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The count stays (as the pilot's view input controls): the last Release runs FinalRelease,
            // which calls this class's virtual Shutdown.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// ViewInputControlInterface of `ViewInputControlNetworkIntxTool`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlNetworkIntxTool {
    fn init(&self) -> bool {
        ViewInputControlNetworkIntxTool::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlNetworkIntxTool::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, cursor_id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, window: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlNetworkIntxTool::on_key_down(
            self,
            std::ptr::from_ref::<Self>(self).cast::<u8>(),
            vkey,
            modifiers,
        )
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlNetworkIntxTool::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkIntxTool::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkIntxTool::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlNetworkIntxTool::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlNetworkIntxTool::on_mouse_exit(self)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod tests_on_mouse_move;

#[cfg(test)]
mod tests_tab_latch;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<IntxToolState>();
    }

    #[test]
    fn new_tool_starts_with_the_given_rule() {
        let t = ViewInputControlNetworkIntxTool::new(7);
        assert_eq!(t.rule_id_get(), 7);
        assert_eq!(t.last_rule_get(), None);
        assert_eq!(t.last_pos_get(), [-1.0; 3]);
        assert_eq!(t.st.borrow().tab_downs, 0);
    }
}
