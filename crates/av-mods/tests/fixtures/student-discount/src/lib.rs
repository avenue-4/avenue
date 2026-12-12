//! student-discount: cheaper rides for one travel type, as an extension of `transit-authority` through the
//! interface `transit.fares@1`. It never touches the fares itself.
//!
//! - Settings: `mode`, the travel type that rides cheaper (default 2, the bus), and `percent`, the discount (default
//!   50).
//! - It sends one discount rule, message kind 1 with the bytes `[mode, percent]`, when it is enabled, when its
//!   settings change, and on every tick. The rule is a lease: the authority keeps it only while it is renewed at each
//!   tick boundary, so the discount ends at the first tick after this mod stops.
//! - Its panel `discount` shows the rule in force ("Type <mode> rides <percent>% off").
//! - Its log gets one line each time the rule changes (enabled, settings changed), never for a renewal.

use avenue_mod_api::{
    Command, Hook, Hooks, InterfaceCommand, PanelSpec, Registrar, SettingValue, SimHost, TabSpec, TickEvent, UiCommand,
    UiWidget,
};

const FARES: &str = "transit.fares";
const DISCOUNT_RULE: u16 = 1;
const PANEL: &str = "discount";

#[derive(Default)]
struct StudentDiscount;

/// The rule the settings ask for: (travel type, percent off).
fn rule(host: &dyn SimHost) -> (u8, u8) {
    let int = |key: &str, default: i64| match host.setting(key) {
        Some(SettingValue::Int(value)) => value,
        _ => default,
    };
    (int("mode", 2).clamp(0, 255) as u8, int("percent", 50).clamp(0, 100) as u8)
}

fn label((mode, percent): (u8, u8)) -> String {
    format!("Type {mode} rides {percent}% off")
}

/// Sends the rule of the settings to the authority.
fn send(host: &mut dyn SimHost) -> (u8, u8) {
    let (mode, percent) = rule(host);
    host.command(Command::Interface(InterfaceCommand::Send {
        interface: FARES.to_owned(),
        major: 1,
        kind: DISCOUNT_RULE,
        bytes: vec![mode, percent],
    }));
    (mode, percent)
}

impl Hooks for StudentDiscount {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Enabled);
        r.subscribe(Hook::SettingsChanged);
        r.subscribe(Hook::Tick);
    }

    fn enabled(&self, host: &mut dyn SimHost) {
        let sent = send(host);
        host.command(Command::Ui(UiCommand::RegisterPanel(PanelSpec {
            id: PANEL.to_owned(),
            title: "Student discount".to_owned(),
            tabs: vec![TabSpec {
                id: "main".to_owned(),
                title: "Rule".to_owned(),
                widgets: vec![UiWidget::Label { id: "rule".to_owned(), text: label(sent) }],
            }],
            width: 200,
            height: 80,
            open: true,
        })));
        host.log(&format!("rule {}", label(sent)));
    }

    fn settings_changed(&self, host: &mut dyn SimHost) {
        let sent = send(host);
        host.command(Command::Ui(UiCommand::SetValue {
            panel_id: PANEL.to_owned(),
            widget_id: "rule".to_owned(),
            value: SettingValue::Text(label(sent)),
        }));
        host.log(&format!("rule {}", label(sent)));
    }

    /// Renews the rule's lease.
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        send(host);
    }
}

avenue_mod_api::export!(StudentDiscount);
