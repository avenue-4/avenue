//! UI Examples: what a code mod can add to the in-game HUD, one small piece of each kind.
//!
//! - A key on the key bar ("Desk") that opens the mod's own panel: live city data (funds, this month's change,
//!   residents, tax rates) and controls that act on the game (tax steppers, a slider, a toggle, a grant button).
//! - A second key ("Tools") whose panel holds buttons alone: the HUD shows such a panel as a menu that drops from
//!   the key of the same id.
//! - A toast when the city opens and after each action.
//! - A HUD line (`readout`) that the theme folder next to this crate (`theme/`) shows in the status strip: a code mod
//!   publishes data, a theme decides where and how it is drawn.
//!
//! How the pieces talk: the mod registers its keys and panels with commands; a click comes back to `ui_action` as
//! the key's id (`desk`), or `<panel>/<widget>` for a control (`desk/grant`) with the control's new value. The mod
//! answers with more commands: it opens and closes its panels and updates its widgets itself.

use std::sync::Mutex;

use avenue_mod_api::sim::{TAX_COMMERCIAL, TAX_INDUSTRIAL, TAX_RESIDENTIAL};
use avenue_mod_api::ui::{HudAnchor, HudSpec, PanelSpec, TabSpec, ToolbarButtonSpec, UiWidget};
use avenue_mod_api::{
    Command, Hook, Hooks, Money, MonthEvent, Registrar, SettingValue, SimHost, TickEvent, UiActionEvent,
};
use avenue_mod_api::{EconomyCommand, UiCommand};

/// The Desk panel (and its key).
const DESK: &str = "desk";
/// The Tools menu (and its key).
const TOOLS: &str = "tools";
/// The always-on line the theme shows in the status strip.
const READOUT: &str = "readout";
/// What a grant gives.
const GRANT: i64 = 10_000;
/// What the monthly grant gives, when it is on.
const MONTHLY_GRANT: i64 = 1_000;
/// The Desk's labels are refreshed every this many ticks while the city runs.
const REFRESH_TICKS: u32 = 20;

/// What the mod remembers between calls.
#[derive(Default)]
struct State {
    desk_open: bool,
    tools_open: bool,
    monthly_grant: bool,
    /// The funds when the month began: the Desk shows the change since.
    month_start: Option<i64>,
    ticks: u32,
    /// The texts the Desk's labels show now, so an unchanged label is not sent again.
    shown: Vec<(String, String)>,
}

#[derive(Default)]
struct UiExamples {
    state: Mutex<State>,
}

impl UiExamples {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Registers the keys, the panels and the HUD line, and says hello. Registering again replaces what has the
    /// same id, so it is safe on every city.
    fn set_up(&self, host: &mut dyn SimHost) {
        let mut state = self.state();
        state.month_start.get_or_insert(host.funds().0);
        host.command(Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
            id: DESK.into(),
            label: "Desk".into(),
            tooltip: "Open the City Desk".into(),
            icon_tgi: None,
        })));
        host.command(Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
            id: TOOLS.into(),
            label: "Tools".into(),
            tooltip: "Quick actions".into(),
            icon_tgi: None,
        })));
        host.command(Command::Ui(UiCommand::RegisterPanel(desk_panel(host, &state))));
        host.command(Command::Ui(UiCommand::RegisterPanel(tools_menu())));
        host.command(Command::Ui(UiCommand::RegisterHud(HudSpec {
            id: READOUT.into(),
            anchor: HudAnchor::BottomLeft,
            widgets: vec![label("trend", &trend_line(host, &state))],
        })));
        state.shown.clear();
        host.command(Command::Ui(UiCommand::ShowToast {
            text: "UI Examples: try the Desk and Tools keys on the key bar".into(),
            seconds: 6.0,
        }));
    }

    /// Sends the Desk's labels that changed, and the status strip's line.
    fn refresh(&self, host: &mut dyn SimHost, state: &mut State) {
        let funds = host.funds().0;
        let residents = host.residential_population();
        let wealth: Vec<String> = (1..=3).map(|w| grouped(i64::from(host.population_by_wealth(w)))).collect();
        let lines = [
            ("funds", money(funds)),
            ("trend", signed_money(funds - state.month_start.unwrap_or(funds))),
            ("residents", grouped(i64::from(residents))),
            ("wealth", wealth.join(" / ")),
            ("rtax", rates(host, TAX_RESIDENTIAL)),
        ];
        for (id, text) in lines {
            let known = state.shown.iter_mut().find(|(shown_id, _)| shown_id == id);
            match known {
                Some((_, shown)) if *shown == text => continue,
                Some((_, shown)) => shown.clone_from(&text),
                None => state.shown.push((id.to_owned(), text.clone())),
            }
            host.command(update(DESK, id, SettingValue::Text(text)));
        }
        host.command(update(READOUT, "trend", SettingValue::Text(trend_line(host, state))));
    }

    /// Sets one tax group's three rates to `rate` and shows the result.
    fn set_taxes(host: &mut dyn SimHost, zone: u32, rate: f32) {
        let rate = rate.clamp(0.0, 20.0);
        for wealth in 1..=3 {
            host.command(Command::Economy(EconomyCommand::SetTaxRate { zone, wealth, rate }));
        }
    }

    /// Opens or closes one of the panels; the key of the same id lights while it is open.
    fn show(host: &mut dyn SimHost, id: &str, open: bool) {
        host.command(Command::Ui(UiCommand::SetPanelOpen { id: id.into(), open }));
    }

    fn grant(host: &mut dyn SimHost, amount: i64, why: &str) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(amount))));
        host.command(Command::Ui(UiCommand::ShowToast {
            text: format!("{why}: {} granted", money(amount)),
            seconds: 3.0,
        }));
    }
}

impl Hooks for UiExamples {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [Hook::Enabled, Hook::CityOpened, Hook::Tick, Hook::Month, Hook::UiAction] {
            r.subscribe(hook);
        }
    }

    fn enabled(&self, host: &mut dyn SimHost) {
        self.set_up(host);
    }

    fn city_opened(&self, host: &mut dyn SimHost) {
        self.state().month_start = None;
        self.set_up(host);
    }

    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        let mut state = self.state();
        state.ticks = state.ticks.wrapping_add(1);
        if state.ticks.is_multiple_of(REFRESH_TICKS) {
            self.refresh(host, &mut state);
        }
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let mut state = self.state();
        state.month_start = Some(host.funds().0);
        if state.monthly_grant {
            Self::grant(host, MONTHLY_GRANT, "Monthly grant");
        }
        self.refresh(host, &mut state);
    }

    fn ui_action(&self, host: &mut dyn SimHost, e: &mut UiActionEvent) {
        let mut state = self.state();
        match (e.id.as_str(), &e.value) {
            // The keys toggle their panel; the panel's close key sends the panel's id with `false`.
            (DESK, value) => {
                state.desk_open = !matches!(value, Some(SettingValue::Bool(false))) && !state.desk_open;
                if state.desk_open {
                    self.refresh(host, &mut state);
                }
                Self::show(host, DESK, state.desk_open);
            }
            (TOOLS, value) => {
                state.tools_open = !matches!(value, Some(SettingValue::Bool(false))) && !state.tools_open;
                Self::show(host, TOOLS, state.tools_open);
            }
            // The Desk's controls.
            ("desk/rtax_down" | "desk/rtax_up", _) => {
                let now = host.tax_rate(TAX_RESIDENTIAL, 1).unwrap_or(9.0);
                let new = if e.id.ends_with("up") { now + 1.0 } else { now - 1.0 }.clamp(0.0, 20.0);
                Self::set_taxes(host, TAX_RESIDENTIAL, new);
                host.command(update(DESK, "rtax", SettingValue::Text(format!("{new:.1}%"))));
                state.shown.retain(|(id, _)| id != "rtax");
            }
            ("desk/ctax", Some(SettingValue::Float(rate))) => {
                #[expect(clippy::cast_possible_truncation, reason = "a tax rate is an f32 between 0 and 20")]
                let rate = (*rate as f32).clamp(0.0, 20.0);
                Self::set_taxes(host, TAX_COMMERCIAL, rate);
                host.command(update(DESK, "ctax", SettingValue::Float(f64::from(rate))));
            }
            ("desk/monthly", Some(SettingValue::Bool(on))) => {
                state.monthly_grant = *on;
                host.command(update(DESK, "monthly", SettingValue::Bool(*on)));
            }
            ("desk/grant", _) => {
                Self::grant(host, GRANT, "City Desk");
                self.refresh(host, &mut state);
            }
            // The Tools menu: each pick acts, says what it did and closes the menu.
            (action, _) if action.starts_with("tools/") => {
                match action {
                    "tools/hello" => host.command(Command::Ui(UiCommand::ShowToast {
                        text: format!(
                            "Hello from UI Examples! The city has {} residents",
                            grouped(i64::from(host.residential_population()))
                        ),
                        seconds: 4.0,
                    })),
                    "tools/grant" => Self::grant(host, GRANT, "Tools"),
                    "tools/taxes_down" | "tools/taxes_up" => {
                        let step = if action.ends_with("up") { 1.0 } else { -1.0 };
                        for zone in [TAX_RESIDENTIAL, TAX_COMMERCIAL, TAX_INDUSTRIAL] {
                            let now = host.tax_rate(zone, 1).unwrap_or(9.0);
                            Self::set_taxes(host, zone, now + step);
                        }
                        let word = if step > 0.0 { "raised" } else { "lowered" };
                        host.command(Command::Ui(UiCommand::ShowToast {
                            text: format!("Every tax rate {word} by 1%"),
                            seconds: 3.0,
                        }));
                        state.shown.retain(|(id, _)| id != "rtax");
                    }
                    _ => return,
                }
                state.tools_open = false;
                Self::show(host, TOOLS, false);
            }
            _ => {}
        }
    }
}

/// The Desk: readouts in rows (a caption on the left, the value on the right), then the controls.
fn desk_panel(host: &dyn SimHost, state: &State) -> PanelSpec {
    let funds = host.funds().0;
    let row = |id: &str, caption: &str, value: String| {
        UiWidget::Row(vec![label(&format!("{id}_caption"), caption), label(id, &value)])
    };
    let commercial = host.tax_rate(TAX_COMMERCIAL, 1).unwrap_or(9.0);
    PanelSpec {
        id: DESK.into(),
        title: "City Desk".into(),
        tabs: vec![TabSpec {
            id: "main".into(),
            title: "Main".into(),
            widgets: vec![
                row("funds", "Funds", money(funds)),
                row("trend", "This month", signed_money(funds - state.month_start.unwrap_or(funds))),
                row("residents", "Residents", grouped(i64::from(host.residential_population()))),
                row("wealth", "By wealth", String::from("-")),
                UiWidget::Separator,
                row("rtax", "Residential tax", rates(host, TAX_RESIDENTIAL)),
                UiWidget::Row(vec![
                    UiWidget::Button { id: "rtax_down".into(), label: "Tax -1%".into() },
                    UiWidget::Button { id: "rtax_up".into(), label: "Tax +1%".into() },
                ]),
                UiWidget::Slider {
                    id: "ctax".into(),
                    label: "Commercial tax %".into(),
                    min: 0.0,
                    max: 20.0,
                    step: 0.5,
                    value: commercial,
                },
                UiWidget::Separator,
                UiWidget::Toggle {
                    id: "monthly".into(),
                    label: format!("Grant {} each month", money(MONTHLY_GRANT)),
                    value: state.monthly_grant,
                },
                UiWidget::Button { id: "grant".into(), label: format!("Grant {} now", money(GRANT)) },
            ],
        }],
        width: 330,
        height: 360,
        open: state.desk_open,
    }
}

/// The Tools menu: buttons alone, so the HUD drops it from the Tools key.
fn tools_menu() -> PanelSpec {
    let item = |id: &str, text: &str| UiWidget::Button { id: id.into(), label: text.into() };
    PanelSpec {
        id: TOOLS.into(),
        title: "Quick actions".into(),
        tabs: vec![TabSpec {
            id: "main".into(),
            title: "Main".into(),
            widgets: vec![
                item("hello", "Say hello"),
                item("grant", &format!("Grant {}", money(GRANT))),
                item("taxes_down", "Lower every tax 1%"),
                item("taxes_up", "Raise every tax 1%"),
            ],
        }],
        width: 250,
        height: 200,
        open: false,
    }
}

fn label(id: &str, text: &str) -> UiWidget {
    UiWidget::Label { id: id.into(), text: text.into() }
}

fn update(panel: &str, widget: &str, value: SettingValue) -> Command {
    Command::Ui(UiCommand::SetValue { panel_id: panel.into(), widget_id: widget.into(), value })
}

/// The status strip's line: this month's change of the funds.
fn trend_line(host: &dyn SimHost, state: &State) -> String {
    let funds = host.funds().0;
    format!("Desk: {} this month", signed_money(funds - state.month_start.unwrap_or(funds)))
}

/// A tax group's rates for the three wealths: one number when they agree.
fn rates(host: &dyn SimHost, zone: u32) -> String {
    let rates: Vec<f32> = (1..=3).filter_map(|wealth| host.tax_rate(zone, wealth)).collect();
    match rates.as_slice() {
        [] => "-".into(),
        [first, rest @ ..] if rest.iter().all(|r| (r - first).abs() < 0.05) => format!("{first:.1}%"),
        _ => rates.iter().map(|r| format!("{r:.1}")).collect::<Vec<_>>().join(" / ") + " %",
    }
}

/// `12,345`.
fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// `§12,345`, `-§120`.
fn money(n: i64) -> String {
    if n < 0 { format!("-§{}", grouped(-n)) } else { format!("§{}", grouped(n)) }
}

/// `+§1,200`, `-§80`, `§0`.
fn signed_money(n: i64) -> String {
    if n > 0 { format!("+{}", money(n)) } else { money(n) }
}

avenue_mod_api::export!(UiExamples);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_like_the_hud() {
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(-999), "-999");
        assert_eq!(money(-1_200), "-§1,200");
        assert_eq!(signed_money(10_000), "+§10,000");
        assert_eq!(signed_money(0), "§0");
    }
}
