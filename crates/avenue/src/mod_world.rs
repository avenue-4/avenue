//! This layer exists only in Avenue: the mod host's view of the open city (`av_mods::WorldView`)
//! and the application of the commands the mods queued (`av_mods::WorldCommand`).
//! No original function matches this layer. Each read goes through the same interface the
//! game's own code uses (the simulator, budget, residential, zone, ordinance and demand
//! simulators, and the simulation grid maps), so a mod sees what the game sees.
//! With no city open every read answers a default. The render hints a mod sets are kept
//! here for the renderer ([`active_render_hints`]).
//! The camera commands drive the free camera of the live camera control
//! (`av_render::free_camera`), and [`sync_mod_shaders`] / [`free_camera_frame`] hand the running
//! mods' WGSL and parameters to the wgpu driver once per drawn frame
//! (`graphic::wgpu_driver::shaders`). The city view's mouse and keys reach the mods' `MouseInput`
//! / `Key` hooks before the game ([`input`]), and [`frame_services`] keeps the mods'
//! cursor capture, settings and in-game UI (toolbar buttons, panels and toasts, [`ui`]) in step
//! once per frame. The same call lays the mods' ground paint on the terrain ([`ground`]) and carries out what a mod
//! asked for during its call and could not be done there: lot zoning ([`lots`]) and autosave ([`save`]). The rule
//! values the mods set ([`rules`]) are merged and published for the engine once per frame, outside every mod call.

pub(crate) mod bridge;
mod build;
mod bulk;
mod catalog;
mod domain;
mod economy;
mod grid;
mod grid_overlay;
mod grids;
mod ground;
pub mod input;
mod lots;
pub(crate) mod map_palette;
mod networks;
pub(crate) mod objects;
mod query;
pub mod rules;
mod save;
mod ui;
mod visuals;

#[cfg(test)]
mod tests_live_commands;

pub use input::{MainThreadInput, cursor_capture_wanted, install_event_pump};
pub use visuals::{free_camera_frame, set_sharpen_hint, sharpen_hint, sync_mod_shaders, track_renderer};

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use av_iface::prelude::ctx;
use av_iface::{DepartmentBudgetInterface, LineItemInterface, Percentage};
use av_mods::WorldView;
use avenue_mod_api::{
    CameraCommand, CameraPose, CellGrid, CellRect, CellXZ, Command, Date, EconomyCommand, GridData, GridMap, Money,
    ObjRef, Query, QueryReply, RenderHint, ZoneType,
};
use framework::cast::*;

/// The render hints in force (one per kind, the last one wins), already checked and clamped by the host.
static RENDER_HINTS: Mutex<Vec<RenderHint>> = Mutex::new(Vec::new());
/// Goes up by one on every hint stored, so the renderer can poll cheaply.
static RENDER_HINTS_REVISION: AtomicU64 = AtomicU64::new(0);

/// This exists only in Avenue: the render hints the mods set, one per kind, for `av_render` /
/// `av_scene3d` to read at their own pace (any thread). Each one already passed the `render-hints`
/// capability check and `RenderHint::clamped`.
pub fn active_render_hints() -> Vec<RenderHint> {
    RENDER_HINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// This exists only in Avenue: goes up by one each time [`active_render_hints`] changes.
pub fn render_hints_revision() -> u64 {
    RENDER_HINTS_REVISION.load(Ordering::Acquire)
}

/// Keeps `hint` in place of the earlier one of its kind.
fn store_render_hint(hint: RenderHint) {
    let mut hints = RENDER_HINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match hints.iter_mut().find(|held| held.kind() == hint.kind()) {
        Some(held) => *held = hint,
        None => hints.push(hint),
    }
    RENDER_HINTS_REVISION.fetch_add(1, Ordering::AcqRel);
}

/// The render property a hint maps to, set where it is safe. `ZoomLodBias` has a property with the same meaning:
/// `kModelLODOffset` (int property 22), which the model maker reads at init and clamps to 0..=2 itself; the
/// property has no negative rows, so a negative bias stores 0. `CasStrength` (percent) sets the strength of the
/// built-in sharpening, which draws nothing under `--vanilla` and in automated runs
/// (`visuals::wanted_sharpen_strength`). `Anisotropy` sets the sampler level of live play only: deterministic,
/// vanilla and automated runs keep level 1, the original's pixels. The other hints have no property of the same
/// unit (pool sizes, fade distance in metres, a vehicle count) and stay in [`active_render_hints`] for the renderer.
fn apply_render_property(hint: RenderHint) {
    match hint {
        RenderHint::ZoomLodBias(bias) => {
            let Some(props) = ctx().try_render_properties() else { return };
            let id = props.int_property_id_from_name("ModelLODOffset");
            if let Ok(id) = u32::try_from(id) {
                props.set_int_value(id, i32::from(bias.max(0)));
            }
        }
        RenderHint::CasStrength(percent) => set_sharpen_hint(f32::from(percent) / 100.0),
        RenderHint::Anisotropy(level) => {
            if !framework::clock::deterministic() && !framework::vanilla::vanilla() && !crate::platform::automated_run()
            {
                graphic::wgpu_driver::render::set_live_anisotropy(u16::from(level));
            }
        }
        RenderHint::VehicleFadeDistance(_)
        | RenderHint::MaxAutomataVehicles(_)
        | RenderHint::TexturePoolMb(_)
        | RenderHint::LabelCacheMb(_)
        | RenderHint::PauseSimOnScroll(_) => {}
    }
}

/// Runs `build` (which makes windows) and puts the keyboard back where it was: a generic window takes the keyboard
/// when it is made, and the mods' overlays (the toolbar strip, the panels, the toasts) must
/// not take it from the city view just by showing up.
fn keeping_keyboard<T>(build: impl FnOnce() -> T) -> T {
    let wm = av_win::services::wm();
    let keyboard = wm.as_ref().and_then(|wm| wm.get_focus());
    let built = build();
    if let Some(wm) = &wm {
        wm.set_focus(keyboard.as_ref());
    }
    built
}

/// How long a changed setting waits before it is written, so a dragged slider writes its file once, not every frame.
const SETTINGS_WRITE_DELAY: Duration = Duration::from_millis(500);
/// How long a settings file that could not be written waits before the next try.
const SETTINGS_RETRY: Duration = Duration::from_secs(30);

thread_local! {
    /// Since when some mod's settings are waiting to be written.
    static SETTINGS_DIRTY_SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The mods' toasts the in-game HUD has not taken yet, oldest first.
    static HUD_TOASTS: RefCell<Vec<HudToast>> = const { RefCell::new(Vec::new()) };
}

/// A message a mod asked to show, as the HUD takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct HudToast {
    pub owner: String,
    pub text: String,
    pub seconds: f32,
}

/// Queues a message for the HUD to draw. Without a HUD nobody takes them: only the newest few are kept.
pub fn push_hud_toast(toast: HudToast) {
    HUD_TOASTS.with_borrow_mut(|queue| {
        if queue.len() >= avenue_mod_api::ui::MAX_PENDING_TOASTS {
            queue.remove(0);
        }
        queue.push(toast);
    });
}

/// The toasts the mods queued since the last call, for the HUD to draw; oldest first.
pub fn take_hud_toasts() -> Vec<HudToast> {
    HUD_TOASTS.with_borrow_mut(std::mem::take)
}

/// Hands the HUD theme a running UI mod names to the HTML HUD (the classic UI when there is none). A theme chosen on
/// the command line or in the environment wins; a build without the `blitz-ui` feature keeps the classic UI.
fn sync_ui_theme(theme: Option<&str>, dir: Option<std::path::PathBuf>) {
    #[cfg(feature = "blitz-ui")]
    crate::ui_bridge::set_mod_theme(theme, dir.as_deref());
    #[cfg(not(feature = "blitz-ui"))]
    let _ = &dir;
    #[cfg(not(feature = "blitz-ui"))]
    if let Some(theme) = theme {
        static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            crate::log_line!(
                "[mods] the UI theme \"{theme}\" needs a build with --features blitz-ui: the classic UI is used"
            );
        }
    }
}

/// The screen the input events of this moment belong to.
pub(crate) fn current_scope() -> avenue_mod_api::Scope {
    if ctx().try_city().is_some() { avenue_mod_api::Scope::City } else { avenue_mod_api::Scope::Region }
}

/// This exists only in Avenue. Once per drawn frame, after `av_mods::site::frame` on the game thread:
/// the held keys and the cursor capture ([`input::frame`]); the settings a `SetSetting` changed
/// written to their `<id>.toml` (`Mods::persist_settings`, [`SETTINGS_WRITE_DELAY`] after the first
/// change); the toasts the mods queued logged to stderr and handed, with the rest of the mods'
/// in-game UI, to the windows that show them ([`ui::frame`]); and the engine's rules and decision sites brought in
/// line with the running mods ([`rules::sync_session`], [`crate::mod_boot::sync_decisions_of`]). No-op without a
/// mod session.
pub fn frame_services() {
    input::frame();
    deferred_requests();
    av_mods::site::with_mods(|mods| {
        rules::sync_session(mods);
        crate::mod_boot::sync_decisions_of(mods);
    });
    rules::publish_current();
    ground::frame();
    grid_overlay::frame();
    let Some(toasts) = av_mods::site::with_mods(|mods| {
        if mods.dirty_settings().is_empty() {
            SETTINGS_DIRTY_SINCE.set(None);
        } else {
            let since = SETTINGS_DIRTY_SINCE.get().unwrap_or_else(Instant::now);
            SETTINGS_DIRTY_SINCE.set(Some(since));
            if since.elapsed() >= SETTINGS_WRITE_DELAY {
                for id in mods.persist_settings() {
                    crate::log_line!("[mods] settings of {id} saved");
                }
                // A file that could not be written (the error is in the Mods screen's problems) is tried again later,
                // not every frame.
                let retry = (!mods.dirty_settings().is_empty()).then(|| Instant::now() + SETTINGS_RETRY);
                SETTINGS_DIRTY_SINCE.set(retry);
            }
        }
        // The theme's files were unpacked at boot into the content folder (`mod_boot`); a built-in theme has none.
        let dir = mods
            .paths()
            .map(|paths| paths.settings_dir.join("content"))
            .and_then(|root| mods.active_ui_theme_dir(&root));
        sync_ui_theme(mods.active_ui_theme(), dir);
        mods.take_toasts()
    }) else {
        return;
    };
    for toast in &toasts {
        crate::log_line!("[mods] {}: {}", toast.owner, toast.text);
        push_hud_toast(HudToast {
            owner: toast.owner.as_str().to_owned(),
            text: toast.text.clone(),
            seconds: toast.seconds,
        });
    }
    ui::frame(toasts);
}

/// Carries out what mods asked for during their calls. Queued commands go before a save, so a save asked
/// for with them holds them. Waits while a modal window is up; with no city the city-scoped requests are dropped,
/// while region commands (such as opening a city) still run.
fn deferred_requests() {
    let modal = av_win::services::wm().is_some_and(|wm| wm.get_modal_win().is_some());
    if ctx().try_city().is_none() {
        save::discard();
        domain::discard_city_commands();
        if !modal {
            domain::drain();
        }
        return;
    }
    if modal {
        return;
    }
    domain::drain();
    save::drain();
}

/// The tax type (index taken by the tax-rate getter and setter, 0..=11) of a tax group and wealth: the group's column of the tax-type table and the wealth's row, as the taxes window uses it.
fn tax_type(zone: u32, wealth: u32) -> Option<i32> {
    let row = match wealth {
        1..=3 => i32::try_from(wealth).ok()? - 1,
        _ => return None,
    };
    match zone {
        avenue_mod_api::sim::TAX_RESIDENTIAL => Some(row),
        avenue_mod_api::sim::TAX_COMMERCIAL => Some(3 + row),
        avenue_mod_api::sim::TAX_INDUSTRIAL => Some(9 + row),
        _ => None,
    }
}

/// The residential demand ids by wealth (R$ 0x1010, R$$ 0x1020, R$$$ 0x1030).
fn residential_demand(wealth: u32) -> Option<u32> {
    (1..=3).contains(&wealth).then(|| 0x1000 + wealth * 0x10)
}

/// The open city, read through `ctx().try_city()` on every call (a host is valid for one call only).
#[derive(Clone, Copy, Debug, Default)]
pub struct CityWorld;

impl WorldView for CityWorld {
    /// The simulator's date, as built for the tick and month events.
    fn date(&self) -> Date {
        let Some(date) = ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date()) else {
            return Date::default();
        };
        Date {
            day_number: date.day_number(),
            day: date.day_of_month().trunc::<u8>(),
            month: date.month().trunc::<u8>(),
            year: date.year(),
        }
    }

    /// The total funds held by the budget.
    fn funds(&self) -> Money {
        let funds = ctx().try_city().and_then(|c| c.get_budget_simulator()).map_or(0, |b| b.get_total_funds());
        Money(funds)
    }

    /// The residential population total.
    fn residential_population(&self) -> u32 {
        ctx()
            .try_city()
            .and_then(|c| c.get_residential_simulator())
            .map_or(0, |r| u32::try_from(r.get_population()).unwrap_or(0))
    }

    fn city_cells(&self) -> (u32, u32) {
        ctx().try_city().map_or((0, 0), |c| {
            (u32::try_from(c.cell_count_x()).unwrap_or(0), u32::try_from(c.cell_count_z()).unwrap_or(0))
        })
    }

    /// Zone type at the given cell; `None` outside the city or when there is no city.
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        let city = ctx().try_city()?;
        if cell.x < 0 || cell.z < 0 || cell.x >= city.cell_count_x() || cell.z >= city.cell_count_z() {
            return None;
        }
        let zone = city.get_zone_manager()?.get_zone_type(cell.x, cell.z);
        u32::try_from(zone).ok().map(ZoneType)
    }

    /// The host's saved id of a lot or the building on it (`av_mods::site_objects`): given while an object mod
    /// listens, kept in the save's `avenue.object_ids` record and matched to the lots again after a load. A
    /// creation serial is a counter of this run, so it is never the id.
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        av_mods::site_objects::saved_object_id(object)
    }

    /// The region screen is up whenever no city is open.
    fn scope(&self) -> avenue_mod_api::Scope {
        if ctx().try_city().is_some() { avenue_mod_api::Scope::City } else { avenue_mod_api::Scope::Region }
    }

    /// Whether the player paused the simulation; `false` with no city.
    fn paused(&self) -> bool {
        ctx().try_city().and_then(|c| c.get_simulator()).is_some_and(|s| s.is_paused())
    }

    /// The tax rate, in percent, for the tax type ([`tax_type`]).
    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        let tax_type = tax_type(zone, wealth)?;
        Some(ctx().try_city()?.get_budget_simulator()?.get_tax_rate(tax_type))
    }

    /// The funding percentage of the department's budget, as a whole percent.
    fn funding(&self, department: u32) -> Option<u32> {
        let budget = ctx().try_city()?.get_budget_simulator()?.get_department_budget(department)?;
        let fraction = budget.get_funding_percentage().0;
        fraction.is_finite().then(|| (fraction * 100.0).round().max(0.0).trunc_sat::<u32>())
    }

    /// Whether the ordinance is currently on.
    fn ordinance_active(&self, id: u32) -> bool {
        ctx().try_city().and_then(|c| c.get_ordinance_simulator()).is_some_and(|o| o.is_ordinance_on(id))
    }

    /// The active demand value for `id`, the value the RCI meter is drawn from.
    fn demand(&self, id: u32) -> f32 {
        ctx()
            .try_city()
            .and_then(|c| c.get_demand_simulator())
            .and_then(|d| d.get_demand(id, 0))
            .map_or(0.0, |d| d.query_active_demand_value())
    }

    /// The supply side of the residential demand of the wealth (`QuerySupplyValue` of 0x1010 / 0x1020 / 0x1030):
    /// the residents the residential simulator counts for that wealth.
    fn population_by_wealth(&self, wealth: u32) -> u32 {
        let Some(id) = residential_demand(wealth) else { return 0 };
        let supply = ctx()
            .try_city()
            .and_then(|c| c.get_demand_simulator())
            .and_then(|d| d.get_demand(id, 0))
            .map_or(0.0, |d| d.query_supply_value());
        if supply.is_finite() { supply.max(0.0).trunc_sat::<u32>() } else { 0 }
    }

    fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
        grid::read(map, rect)
    }

    /// The free camera's pose of the live `CameraControlImpl` (`free_pose`), also while the game's camera is on.
    fn camera_pose(&self) -> Option<CameraPose> {
        visuals::camera_pose()
    }

    /// What is on each cell of the rectangle: its networks, zone, water and lot.
    fn cells(&self, rect: CellRect) -> Option<CellGrid> {
        build::cells(rect)
    }

    /// The city cell under the cursor, from the 3D view's terrain pick.
    fn hovered_cell(&self) -> Option<CellXZ> {
        build::hovered_cell()
    }

    /// The ground point under a window point, from the 3D view's terrain pick.
    fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        build::ground_at(x, y)
    }

    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        build::resource_loaded(type_id, group, instance)
    }

    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        build::plugin_file_loaded(name_part)
    }

    fn query(&self, query: &Query) -> QueryReply {
        query::answer(query, self.date())
    }

    fn placed_objects(&self, owner: &str, request: u32) -> QueryReply {
        domain::placed_objects(owner, request)
    }

    /// The one way a command reaches the game. The simple, in-order effects (the economy's direct changes, the
    /// camera, the render hints) are carried out at once; the rest is checked and queued for [`domain::drain`],
    /// which runs once the mod's call is over.
    fn apply_command(&self, owner: &str, command: &Command) -> Result<(), String> {
        match command {
            Command::Economy(economy) if is_immediate(economy) => {
                economy.check()?;
                economy_now(economy)
            }
            Command::Camera(CameraCommand::SetRenderHint(hint)) => {
                store_render_hint(*hint);
                apply_render_property(*hint);
                Ok(())
            }
            Command::Camera(camera) => {
                visuals::apply_camera(camera);
                Ok(())
            }
            // No system runs in the city yet: the mod hears so in its log rather than being told it was done.
            Command::System { .. } => Err(avenue_mod_api::support::NO_SYSTEM.to_owned()),
            Command::Rules(rules_command) => rules::apply_rule_command(owner, rules_command),
            other => domain::request(owner, other, framework::clock::deterministic()),
        }
    }
}

/// The label and the value a read-only widget shows as one line, for the windows and the HUD that draw the widgets
/// that have no control of their own here: a text field and a choice show what they hold, a progress bar its percent,
/// a swatch its colour as hex and an icon its tooltip. `None` for the other widgets.
pub(crate) fn readout(widget: &avenue_mod_api::UiWidget) -> Option<(String, String)> {
    use avenue_mod_api::UiWidget;
    match widget {
        UiWidget::TextInput { label, value, .. } => Some((label.clone(), value.clone())),
        UiWidget::Choice { label, options, selected, .. } => {
            Some((label.clone(), options.get(usize::from(*selected)).cloned().unwrap_or_default()))
        }
        UiWidget::Progress { label, value, .. } => {
            let percent = (value.clamp(0.0, 1.0) * 100.0).round().trunc_sat::<u32>();
            Some((label.clone(), format!("{percent}%")))
        }
        UiWidget::Swatch { label, rgba: [r, g, b, a], .. } => {
            let value =
                if *a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") };
            Some((label.clone(), value))
        }
        UiWidget::Icon { tooltip, .. } => Some((tooltip.clone(), String::new())),
        _ => None,
    }
}

/// The lines of a table, the header first, with the cells of a line side by side.
pub(crate) fn table_lines(columns: &[String], rows: &[Vec<String>]) -> Vec<String> {
    std::iter::once(columns).chain(rows.iter().map(Vec::as_slice)).map(|cells| cells.join("   ")).collect()
}

/// Whether an economy command is carried out at once, inside the mod's call ([`economy_now`]); the others are
/// checked and queued ([`domain::request`]).
fn is_immediate(command: &EconomyCommand) -> bool {
    !matches!(
        command,
        EconomyCommand::IssueBond { .. }
            | EconomyCommand::SetTransientCapRelief { .. }
            | EconomyCommand::SetDemandCapRelief { .. }
            | EconomyCommand::SetYearToDate { .. }
            | EconomyCommand::PostLedger { .. }
    )
}

/// A department's budget and one of its line items.
type BudgetLine = (Rc<dyn DepartmentBudgetInterface>, Rc<dyn LineItemInterface>);

/// The department budget and its line item `item`, of the open city.
fn line_item(department: u32, item: u32) -> Option<BudgetLine> {
    let budget = ctx().try_city()?.get_budget_simulator()?.get_department_budget(department)?;
    let line = budget.get_line_item(item)?;
    Some((budget, line))
}

/// Carries out one economy command that has an immediate effect on the open city's budget; with no city it does
/// nothing. `Deposit`/`Withdraw` go to the budget simulator's deposit and withdraw, tax rates and funding are set as
/// the budget windows do, and an ordinance is turned on only if the city has it available.
///
/// # Errors
/// The documented refusal of a line item a mod may not remove ([`remove_line`]); the other commands are not refused
/// here.
fn economy_now(command: &EconomyCommand) -> Result<(), String> {
    match *command {
        EconomyCommand::Deposit(Money(amount)) => {
            if let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) {
                budget.deposit_funds(amount);
                grids::invalidate();
            }
        }
        EconomyCommand::Withdraw(Money(amount)) => {
            if let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) {
                budget.withdraw_funds(amount);
                grids::invalidate();
            }
        }
        EconomyCommand::SetTaxRate { zone, wealth, rate } => {
            let budget = ctx().try_city().and_then(|c| c.get_budget_simulator());
            match (tax_type(zone, wealth), budget) {
                (Some(tax_type), Some(budget)) => {
                    budget.set_tax_rate(tax_type, rate);
                    grids::invalidate();
                }
                (None, _) => crate::log_line!("[mods] no tax rate for group {zone}, wealth {wealth}; dropped"),
                (_, None) => {}
            }
        }
        // The game caps the funding at the department's maximum and ignores it when the funding is fixed.
        EconomyCommand::SetFunding { department, pct } => {
            let budget = ctx().try_city().and_then(|c| c.get_budget_simulator());
            match budget.and_then(|b| b.get_department_budget(department)) {
                Some(d) => {
                    d.set_funding_percentage(&Percentage(pct.to_f32_lossy() / 100.0), 0);
                    grids::invalidate();
                }
                None => crate::log_line!("[mods] no department {department:#x}; the funding change was dropped"),
            }
        }
        EconomyCommand::SetOrdinance { id, enabled } => {
            let Some(ordinances) = ctx().try_city().and_then(|c| c.get_ordinance_simulator()) else { return Ok(()) };
            if enabled && !ordinances.is_ordinance_available(id) {
                crate::log_line!("[mods] ordinance {id:#x} is not available; it was not turned on");
            } else if !ordinances.set_ordinance_on(id, enabled) {
                crate::log_line!("[mods] SetOrdinanceOn({id:#x}, {enabled}) was refused");
            } else {
                grids::invalidate();
            }
        }
        // The line's current expense follows its full expense, as when the game itself changes it.
        EconomyCommand::SetLineItemFullExpenses { department, item, amount: Money(amount) } => {
            if ctx().try_city().is_none() {
                return Ok(());
            }
            match line_item(department, item) {
                Some((budget, line)) => {
                    line.set_full_expenses(amount);
                    budget.recalculate_all_line_item_current_expenses();
                    grids::invalidate();
                }
                None => crate::log_line!("[mods] no line item {item:#x} in department {department:#x}; dropped"),
            }
        }
        EconomyCommand::RemoveLineItem { department, item } => {
            let budget = ctx().try_city().and_then(|c| c.get_budget_simulator());
            return remove_line(budget.as_ref(), department, item);
        }
        // Queued, not immediate ([`is_immediate`]).
        EconomyCommand::IssueBond { .. }
        | EconomyCommand::SetTransientCapRelief { .. }
        | EconomyCommand::SetDemandCapRelief { .. }
        | EconomyCommand::SetYearToDate { .. }
        | EconomyCommand::PostLedger { .. } => {}
    }
    Ok(())
}

/// A mod's `RemoveLineItem` on the open city's `budget` (none: nothing to do). The game validates it: only a
/// building-type line goes, and a line a simulator keeps is refused with the support table's reason, so no
/// simulator finds its own line gone ([`av_sim::department_budget::remove_line_item_for_mod`]).
///
/// # Errors
/// [`avenue_mod_api::support::SIMULATOR_LINE`] for a line a simulator keeps.
fn remove_line(
    budget: Option<&Rc<dyn av_iface::BudgetSimulatorInterface>>,
    department: u32,
    item: u32,
) -> Result<(), String> {
    let Some(budget) = budget else { return Ok(()) };
    let removed = match budget.get_department_budget(department) {
        Some(d) => av_sim::department_budget::remove_line_item_for_mod(&*d, item)?,
        None => false,
    };
    if removed {
        grids::invalidate();
    } else {
        crate::log_line!("[mods] no line item {item:#x} in department {department:#x}; dropped");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A building development simulator that names every building type with an empty name.
    struct Names;
    impl framework::Object for Names {}
    impl av_testkit::api::FakeBuildingDevelopmentSimulatorInterface for Names {
        fn get_building_name(&self, _building_type: u32) -> av_iface::EngineString {
            av_iface::EngineString::new()
        }
    }

    /// Behaviour: a mod's `RemoveLineItem` removes a building-type line of the city's budget; the power
    /// department's own line is refused with the support table's reason and stays; an unknown department or line,
    /// or no budget at all, removes nothing and refuses nothing.
    /// Why: the host validates a guest's budget edit; the power pass reads its line on every cycle and panicked when
    /// a mod had removed it.
    #[test]
    fn a_mod_removes_a_building_type_line_but_not_a_simulators_line() {
        use av_iface::BudgetSimulatorInterface;
        use av_sim::power_simulator::{DEPARTMENT_ID, LINE_ITEM_ID, LINE_ITEM_NAME};
        let sim = av_sim::budget_simulator::BudgetSimulator::new();
        let budget: Rc<dyn BudgetSimulatorInterface> = sim.clone();
        let _world = av_testkit::World::builder()
            .bus()
            .budget_sim(budget.clone())
            .building_development_sim(Rc::new(Names))
            .build();
        let power = budget.create_department_budget(DEPARTMENT_ID.0, DEPARTMENT_ID.1).expect("the power department");
        power.create_line_item(LINE_ITEM_ID, false).expect("its line").set_name(LINE_ITEM_NAME.0, LINE_ITEM_NAME.1);
        power.create_line_item_for_building_type(0x1234_5678, true).expect("a building-type line");
        let budget = Some(&budget);
        let department = DEPARTMENT_ID.0;
        let refused = Err(avenue_mod_api::support::SIMULATOR_LINE.to_owned());
        assert_eq!(remove_line(budget, department, LINE_ITEM_ID), refused);
        assert!(power.get_line_item(LINE_ITEM_ID).is_some(), "the power line stays");
        assert_eq!(remove_line(budget, department, 0x1234_5678), Ok(()));
        assert!(power.get_line_item(0x1234_5678).is_none(), "the building-type line is gone");
        assert_eq!(remove_line(budget, department, 0x1234_5678), Ok(()), "already gone");
        assert_eq!(remove_line(budget, 0x0bad, LINE_ITEM_ID), Ok(()), "no such department");
        assert_eq!(remove_line(None, department, LINE_ITEM_ID), Ok(()), "no city");
    }

    /// Behaviour: the tax group and wealth pick the tax type of the taxes window.
    /// Why: the tax-type table's columns are R from index 0, C from 3, I from 9.
    #[test]
    fn tax_groups_map_to_the_windows_tax_types() {
        assert_eq!(tax_type(0, 1), Some(0));
        assert_eq!(tax_type(0, 3), Some(2));
        assert_eq!(tax_type(1, 1), Some(3));
        assert_eq!(tax_type(2, 3), Some(11));
        assert_eq!(tax_type(3, 1), None);
        assert_eq!(tax_type(0, 0), None);
        assert_eq!(tax_type(0, 4), None);
        assert_eq!(residential_demand(2), Some(0x1020));
        assert_eq!(residential_demand(0), None);
    }

    /// Behaviour: with no city open every sim read answers its default and a hint is still kept for the renderer.
    /// Why: port-only; a mod may run before a city is open (the Mods screen, live enable).
    #[test]
    fn with_no_city_the_reads_are_defaults_and_hints_are_kept() {
        let world = CityWorld;
        assert_eq!(world.tax_rate(0, 1), None);
        assert_eq!(world.funding(1), None);
        assert!(!world.ordinance_active(1));
        assert_eq!(world.demand(0x1010), 0.0);
        assert_eq!(world.population_by_wealth(1), 0);
        assert_eq!(world.grid(GridMap::Crime, CellRect { x0: 0, z0: 0, x1: 4, z1: 4 }), None);
        assert!(!world.paused());
        assert_eq!(world.ground_at(10.0, 10.0), None);
        assert_eq!(world.saved_id(ObjRef::from_raw(1)), None);
        let before = render_hints_revision();
        let hint = |mb| Command::Camera(CameraCommand::SetRenderHint(RenderHint::TexturePoolMb(mb)));
        world.apply_command("test", &hint(512)).expect("kept");
        world.apply_command("test", &hint(1024)).expect("kept");
        assert!(render_hints_revision() >= before + 2);
        let hints = active_render_hints();
        assert_eq!(hints.iter().filter(|h| matches!(h, RenderHint::TexturePoolMb(_))).count(), 1);
        assert!(hints.contains(&RenderHint::TexturePoolMb(1024)));
    }

    /// Serialises the tests that write the process-global live anisotropy.
    static ANISOTROPY_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// Behaviour: a mod's `CasStrength` render hint, carried through the command path, sets the strength the
    /// built-in sharpening draws with (percent to `0.0..=1.0`); `CasStrength(0)` turns it back off.
    /// Why: port-only; the hint is the generic way a mod with `render-hints` asks for sharpening.
    #[test]
    fn a_cas_strength_hint_reaches_the_sharpening() {
        let _lock = visuals::SHARPEN_HINT_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let hint = |p| Command::Camera(CameraCommand::SetRenderHint(RenderHint::CasStrength(p)));
        CityWorld.apply_command("test-mod", &hint(50)).expect("kept");
        assert_eq!(sharpen_hint(), 0.5);
        CityWorld.apply_command("test-mod", &hint(0)).expect("kept");
        assert_eq!(sharpen_hint(), 0.0);
    }

    /// Behaviour: a mod's `Anisotropy` render hint sets the sampler level live play asks for; under a deterministic
    /// clock the hint leaves the faithful level 1. Why: port-only; automated and deterministic runs keep the
    /// original's pixels, a live mod with `render-hints` gets the filtering it asked for.
    #[test]
    fn an_anisotropy_hint_reaches_the_sampler_level() {
        use graphic::wgpu_driver::render::{live_anisotropy, set_live_anisotropy};
        let _lock = ANISOTROPY_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let hint = |level| Command::Camera(CameraCommand::SetRenderHint(RenderHint::Anisotropy(level)));
        CityWorld.apply_command("test-mod", &hint(8)).expect("kept");
        assert_eq!(live_anisotropy(), 8);
        CityWorld.apply_command("test-mod", &hint(1)).expect("kept");
        assert_eq!(live_anisotropy(), 1);
        {
            let _deterministic = framework::clock::deterministic_on_this_thread(true);
            CityWorld.apply_command("test-mod", &hint(8)).expect("kept");
            assert_eq!(live_anisotropy(), 1, "deterministic runs keep the faithful level");
        }
        set_live_anisotropy(1);
    }

    /// On the month: asks for 50 % sharpening and 8x anisotropy.
    struct Sharpener;

    impl avenue_mod_api::Hooks for Sharpener {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.subscribe(avenue_mod_api::Hook::Month);
        }

        fn month(&self, host: &mut dyn avenue_mod_api::SimHost, _e: &mut avenue_mod_api::MonthEvent) {
            host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::CasStrength(50))));
            host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::Anisotropy(8))));
        }
    }

    /// Behaviour: a running mod's `CasStrength` and `Anisotropy` hints reach the sharpening and the sampler level
    /// through the real runtime and `CityWorld`; disabling that mod live hands the game the renderer's own values, so
    /// the sharpening goes back to off (0.0) and the sampler level to 1.
    /// Why: W45 item 8: the renderer kept a disabled mod's sharpening and filtering until the game restarted.
    #[test]
    fn disabling_the_hint_owner_restores_the_sharpening_and_the_sampler_level() {
        use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
        use graphic::wgpu_driver::render::{live_anisotropy, set_live_anisotropy};
        let _sharpen = visuals::SHARPEN_HINT_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _anisotropy = ANISOTROPY_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().expect("a temp folder");
        let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("sharpener").expect("an id"), true);
        choices.set_trusted("sharpener@1.0.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let manifest = "id = \"sharpener\"\nname = \"sharpener\"\nversion = \"1.0.0\"\napi = \"1.1\"\n\
                        kind = \"native\"\ncapabilities = [\"render-hints\"]\n[native]\nbuild = \"test\"\n";
        let entry = || avenue_mod_api::NativeMod {
            api: avenue_mod_api::API,
            create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Sharpener) },
        };
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest, entry }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        let carry_out = |orders: Vec<av_mods::Order>| {
            for order in orders {
                CityWorld.apply_command(order.owner.as_str(), &order.command).expect("carried out");
            }
        };
        let mut out = Vec::new();
        mods.month(&CityWorld, &mut avenue_mod_api::MonthEvent { date: Date::default() }, &mut out);
        carry_out(out);
        assert_eq!((sharpen_hint(), live_anisotropy()), (0.5, 8), "the hints are in force");
        let mut out = Vec::new();
        mods.disable_live_in(&CityWorld, "sharpener", &mut out).expect("disabled");
        carry_out(out);
        assert_eq!((sharpen_hint(), live_anisotropy()), (0.0, 1), "the renderer's own values are back");
        set_live_anisotropy(1);
        set_sharpen_hint(0.0);
    }

    #[test]
    fn world_view_wires_queries_placed_objects_and_commands() {
        use avenue_mod_api::SimGrid;
        use avenue_mod_api::{EnvCommand, RegionCommand, ToolCommand};
        let world = CityWorld;
        assert_eq!(world.query(&Query::SeaLevel), QueryReply::Unsupported);
        assert_eq!(world.query(&Query::Grid { kind: SimGrid::Crime }), QueryReply::Grid(None));
        assert_eq!(world.placed_objects("test-mod", 1), QueryReply::Unsupported);
        assert_eq!(world.apply_command("test-mod", &Command::Env(EnvCommand::SetPaused(true))), Ok(()));
        assert_eq!(world.apply_command("test-mod", &Command::Tool(ToolCommand::Disarm)), Ok(()));
        assert!(world.apply_command("test-mod", &Command::Region(RegionCommand::RefreshThumbnail)).is_err());
        // Draining deferred requests with no city open discards city-scoped commands cleanly.
        deferred_requests();
    }

    /// Behaviour: the API 1.1 commands reach the world: a rule out of its range, a date that is not one and the
    /// commands the game cannot carry out yet are refused at once; a bulk bracket is taken.
    /// Why: a mod learns in its own call what the game will not do, and no exhaustive match drops a command.
    #[test]
    fn api_1_1_commands_are_routed_or_refused() {
        use avenue_mod_api::{EnvCommand, JobCommand, Rule, RuleCommand, WorldEditCommand};
        let world = CityWorld;
        let apply = |command: Command| world.apply_command("test-mod", &command);
        assert!(apply(Command::Rules(RuleCommand::Set(Rule::MaxCitySide(100)))).is_err(), "not whole region units");
        assert!(apply(Command::Env(EnvCommand::SetDate { year: 2001, month: 2, day: 29 })).is_err());
        assert_eq!(apply(Command::Env(EnvCommand::StepTimePassage)), Ok(()), "queued for live play");
        assert_eq!(apply(Command::Economy(EconomyCommand::RemoveLineItem { department: 1, item: 2 })), Ok(()));
        let relief =
            EconomyCommand::SetTransientCapRelief { building_type: avenue_mod_api::BuildingTypeId(1), amount: 1.0 };
        // With no city open (the region view) the city's own commands are refused with the table's reason.
        let no_city = Err(avenue_mod_api::support::NEEDS_CITY.to_owned());
        assert_eq!(apply(Command::Economy(relief)), no_city);
        assert_eq!(apply(Command::Economy(EconomyCommand::SetYearToDate { line: 1, values: vec![] })), no_city);
        assert_eq!(apply(Command::WorldEdit(WorldEditCommand::BeginBulk)), Ok(()));
        assert_eq!(apply(Command::WorldEdit(WorldEditCommand::EndBulk)), Ok(()));
        let found = WorldEditCommand::FoundCity { name: "Town".to_owned(), funds: Money(1), date: Date::default() };
        assert_eq!(apply(Command::WorldEdit(found)), no_city);
        assert!(apply(Command::Job(JobCommand::Progress { done: 1, total: 2 })).is_err());
        deferred_requests();
    }

    /// Behaviour: a system command the city has no system for is refused with the reason, not dropped as done.
    /// Why: a mod told `Ok` believes its system acted; the refusal lands in its log instead.
    #[test]
    fn command_system_is_refused_not_dropped() {
        use avenue_mod_api::SystemId;
        let command = Command::System { system: SystemId(1), command: 2, arguments: vec![] };
        let refused = CityWorld.apply_command("test-mod", &command).expect_err("refused");
        assert_eq!(refused, avenue_mod_api::support::NO_SYSTEM);
    }

    /// Behaviour: every command the support table marks rejected is refused by the city with exactly the table's
    /// reason. Why: the table is what authors read; the game must answer the same.
    #[test]
    fn rejected_commands_return_the_documented_reason() {
        use avenue_mod_api::support::{Support, command_support};
        use avenue_mod_api::{
            JobCommand, RegionCommand, ResourceCommand, SystemId, TerrainCommand, Tgi, ToolCommand, ToolRef,
        };
        let tgi = Tgi { type_id: 1, group_id: 2, instance_id: 3 };
        let rect = avenue_mod_api::CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
        let samples = [
            Command::System { system: SystemId(1), command: 2, arguments: vec![] },
            Command::Tool(ToolCommand::Arm(ToolRef::Prop { prop: tgi })),
            Command::Terrain(TerrainCommand::Smooth { rect, strength: 0.5 }),
            Command::Region(RegionCommand::RefreshThumbnail),
            Command::Resources(ResourceCommand::RegisterOrdinance { exemplar: tgi }),
            Command::Job(JobCommand::Cancel),
        ];
        for command in samples {
            let (name, support) = command_support(&command);
            let Support::Rejected(why) = support else { panic!("{name} is not marked rejected: {support:?}") };
            assert_eq!(CityWorld.apply_command("test-mod", &command), Err(why.to_owned()), "{name}");
        }
        deferred_requests();
    }
}
