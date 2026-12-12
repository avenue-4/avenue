//! transit-authority: a city's bus and rail fares, in one mod that touches traffic, economy, UI and its own saved
//! data, and that other mods extend through the versioned interface `transit.fares@1`.
//!
//! The fares:
//! - The fare table starts at bus (travel type 2) 4 and rail (travel type 3) 6.
//! - A routed commute trip pays, per commuter, the fare in force of every fared travel type its route uses (a trip by
//!   bus then rail pays both). Its commuters count once as riders when it pays any fare. A trip not found, or using
//!   no fared type, pays nothing.
//! - A discount rule takes `off` percent (0 to 100) from the fare of one travel type, truncated:
//!   `now = base * (100 - off) / 100`. When several rules name one type, the largest wins; rules never stack.
//!
//! Traffic:
//! - Every routed commute trip (`CommuteTrip`, asked for one call per trip) is charged and counted when it happens,
//!   at the fares in force then.
//! - Before the route slot publishes an inputs revision (`RouteCostTransform`, hook 77), the authority adds one
//!   minute (60 000 milli-cost) per unit of the bus fare in force to the bus edge 4014. That moves the search
//!   objective only.
//!
//! Economy: each month (`Month`) it posts the revenue charged since the last month as one balanced ledger
//! transaction `transit_fares`: city funds `+revenue`, the mod account `riders` `-revenue`. It posts nothing for a
//! month without revenue.
//!
//! UI:
//! - The panel `fares` has the label `bus` ("Bus fare <now>") and the button `raise`. Pressing the button adds 1 to
//!   the base bus fare.
//! - Each query gets two lines in the section "Transit": "Bus fare" `<now> (base <base>)`, and "Riders" with the
//!   riders counted since the city began.
//!
//! Saved data: the city record `state` holds, in its own layout, the fare table, the live discount rules, the
//! month's revenue so far, the ridership and the authority's tick count. Every hook reads it and writes it back, so
//! the instance holds nothing a save would lose.
//!
//! The interface `transit.fares@1`:
//! - Message kind 1 is a discount rule, two bytes `[travel type, off percent]`. A sender's rule for a type replaces
//!   its earlier one.
//! - A rule lives while its sender renews it: the authority keeps a rule renewed at the latest tick boundary and
//!   drops it at the first tick that brought no renewal. So a rule of a mod that stopped running is gone at the next
//!   tick. The runtime also tells a provider when a user stops (the host notice of hook 80, checked with
//!   `InterfaceMessage::is_user_left`). This fixture does not read the notice and keeps the renewal lease, so a user
//!   that stops renewing loses its rules either way.
//! - The read model is published at every tick. It is UTF-8 text, one line per row, in this order:
//!   - `fare mode=<type> base=<base> now=<now>` for each fare;
//!   - `rule from=<mod> mode=<type> off=<percent>` for each live rule;
//!   - `riders total=<riders>`.

use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::wire::{Wire, WireError, from_bytes, to_bytes};
use avenue_mod_api::{
    AttachmentType, Codec, Command, CommuteTripEvent, CostDelta, EconomyCommand, Holder, Hook, Hooks, InterfaceCommand,
    InterfaceMessagesEvent, MonthEvent, PanelSpec, QueryEvent, QueryLine, Registrar, RouteCostTransformEvent,
    SettingValue, SimHost, SimView, TabSpec, TickEvent, UiActionEvent, UiCommand, UiWidget,
};

/// The interface the authority provides, and its major.
pub const FARES: &str = "transit.fares";
pub const MAJOR: u16 = 1;
/// The message kind of a discount rule.
pub const DISCOUNT_RULE: u16 = 1;
/// The bus travel type, the bus edge it prices and the milli-cost per unit of fare.
pub const BUS: u8 = 2;
pub const BUS_EDGE: u32 = 4014;
pub const MS_PER_FARE: i32 = 60_000;
/// The fare table a city starts with: (travel type, base fare).
pub const START_FARES: [(u8, u32); 2] = [(BUS, 4), (3, 6)];

const PANEL: &str = "fares";

/// The authority's whole state, saved with the city.
static STATE: AttachmentType<Vec<u8>> = AttachmentType::new("transit-authority", "state", Codec::BYTES);

/// One live discount rule.
#[derive(Clone, PartialEq, Debug)]
struct Rule {
    from: String,
    mode: u8,
    off: u8,
    /// The authority tick it was last renewed for.
    renewed: u64,
}

#[derive(Clone, PartialEq, Debug)]
struct State {
    /// The ticks the authority has run.
    tick: u64,
    /// (travel type, base fare).
    fares: Vec<(u8, u32)>,
    rules: Vec<Rule>,
    /// The revenue charged since the last month.
    revenue: i64,
    /// The riders since the city began.
    riders: u64,
}

impl Default for State {
    fn default() -> Self {
        State { tick: 0, fares: START_FARES.to_vec(), rules: Vec::new(), revenue: 0, riders: 0 }
    }
}

impl Wire for State {
    fn encode(&self, out: &mut Vec<u8>) {
        self.tick.encode(out);
        self.fares.encode(out);
        let rules: Vec<(String, (u8, u8), u64)> =
            self.rules.iter().map(|rule| (rule.from.clone(), (rule.mode, rule.off), rule.renewed)).collect();
        rules.encode(out);
        self.revenue.encode(out);
        self.riders.encode(out);
    }

    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let tick = u64::decode(input)?;
        let fares = Vec::<(u8, u32)>::decode(input)?;
        let rules = Vec::<(String, (u8, u8), u64)>::decode(input)?
            .into_iter()
            .map(|(from, (mode, off), renewed)| Rule { from, mode, off, renewed })
            .collect();
        Ok(State { tick, fares, rules, revenue: i64::decode(input)?, riders: u64::decode(input)? })
    }
}

impl State {
    fn read(view: &(impl SimView + ?Sized)) -> State {
        STATE.get(view, Holder::City).and_then(|bytes| from_bytes(&bytes).ok()).unwrap_or_default()
    }

    fn write(&self, host: &mut (impl SimHost + ?Sized)) {
        STATE.set(host, Holder::City, to_bytes(self));
    }

    fn base(&self, mode: u8) -> Option<u32> {
        self.fares.iter().find(|(fared, _)| *fared == mode).map(|&(_, base)| base)
    }

    /// The fare of `mode` in force: its base less the largest live rule on it.
    fn now(&self, mode: u8) -> Option<u32> {
        let off = self.rules.iter().filter(|rule| rule.mode == mode).map(|rule| u32::from(rule.off)).max();
        self.base(mode).map(|base| base * (100 - off.unwrap_or(0)) / 100)
    }

    fn read_model(&self) -> String {
        let mut text = String::new();
        for &(mode, base) in &self.fares {
            let now = self.now(mode).unwrap_or(base);
            text.push_str(&format!("fare mode={mode} base={base} now={now}\n"));
        }
        for rule in &self.rules {
            text.push_str(&format!("rule from={} mode={} off={}\n", rule.from, rule.mode, rule.off));
        }
        text.push_str(&format!("riders total={}\n", self.riders));
        text
    }

    fn bus_label(&self) -> String {
        format!("Bus fare {}", self.now(BUS).unwrap_or(0))
    }
}

#[derive(Default)]
struct TransitAuthority;

impl TransitAuthority {
    /// Shows the bus fare in force on the panel.
    fn show(host: &mut dyn SimHost, state: &State) {
        host.command(Command::Ui(UiCommand::SetValue {
            panel_id: PANEL.to_owned(),
            widget_id: "bus".to_owned(),
            value: SettingValue::Text(state.bus_label()),
        }));
    }
}

impl Hooks for TransitAuthority {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Enabled);
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::Month);
        r.subscribe(Hook::CommuteTrip);
        // One call per trip: a record written in a call is read back only from the next call, and a host that
        // gathers notices would hand every trip of a tick to one call.
        r.immediate(Hook::CommuteTrip);
        r.subscribe(Hook::RouteCostTransform);
        r.subscribe(Hook::UiAction);
        r.subscribe(Hook::QueryLines);
        r.attachment(&STATE);
        r.interface_handler(FARES, MAJOR);
    }

    fn enabled(&self, host: &mut dyn SimHost) {
        let state = State::read(host);
        let widgets = vec![
            UiWidget::Label { id: "bus".to_owned(), text: state.bus_label() },
            UiWidget::Button { id: "raise".to_owned(), label: "Raise the bus fare".to_owned() },
        ];
        host.command(Command::Ui(UiCommand::RegisterPanel(PanelSpec {
            id: PANEL.to_owned(),
            title: "Transit authority".to_owned(),
            tabs: vec![TabSpec { id: "main".to_owned(), title: "Fares".to_owned(), widgets }],
            width: 240,
            height: 120,
            open: true,
        })));
    }

    /// Takes the discount rules; each renewed rule lives through this tick.
    fn interface_messages(&self, host: &mut dyn SimHost, e: &mut InterfaceMessagesEvent) {
        let mut state = State::read(host);
        let before = state.bus_label();
        for message in &e.messages {
            let (DISCOUNT_RULE, &[mode, off]) = (message.kind, message.bytes.as_slice()) else { continue };
            let off = off.min(100);
            let renewed = state.tick + 1;
            match state.rules.iter_mut().find(|rule| rule.from == message.from && rule.mode == mode) {
                Some(rule) => {
                    rule.off = off;
                    rule.renewed = renewed;
                }
                None => state.rules.push(Rule { from: message.from.clone(), mode, off, renewed }),
            }
        }
        if state.bus_label() != before {
            Self::show(host, &state);
        }
        state.write(host);
    }

    /// Counts the tick, drops the rules this tick's boundary did not renew, and publishes the fare table.
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        let mut state = State::read(host);
        let before = state.bus_label();
        state.tick += 1;
        let tick = state.tick;
        state.rules.retain(|rule| rule.renewed >= tick);
        host.command(Command::Interface(InterfaceCommand::Publish {
            interface: FARES.to_owned(),
            major: MAJOR,
            bytes: state.read_model().into_bytes(),
        }));
        if state.bus_label() != before {
            Self::show(host, &state);
        }
        state.write(host);
    }

    fn commute_trip(&self, host: &mut dyn SimHost, e: &mut CommuteTripEvent) {
        if !e.found {
            return;
        }
        let mut state = State::read(host);
        let fare: u32 = state
            .fares
            .iter()
            .filter(|(mode, _)| e.modes.contains(mode))
            .map(|&(mode, _)| state.now(mode).unwrap_or(0))
            .sum();
        let fared = state.fares.iter().any(|(mode, _)| e.modes.contains(mode));
        if !fared {
            return;
        }
        state.revenue += i64::from(fare) * i64::from(e.commuters);
        state.riders += u64::from(e.commuters);
        state.write(host);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let mut state = State::read(host);
        let revenue = std::mem::take(&mut state.revenue);
        if revenue > 0 {
            host.command(Command::Economy(EconomyCommand::PostLedger {
                transaction: LedgerTransaction {
                    line: "transit_fares".to_owned(),
                    entries: vec![
                        LedgerEntry { account: LedgerAccount::CityFunds, amount: revenue },
                        LedgerEntry { account: LedgerAccount::Mod { name: "riders".to_owned() }, amount: -revenue },
                    ],
                },
            }));
        }
        state.write(host);
    }

    fn route_cost_transform(&self, view: &dyn SimView, _e: &RouteCostTransformEvent) -> Vec<CostDelta> {
        let state = State::read(view);
        let fare = i32::try_from(state.now(BUS).unwrap_or(0)).unwrap_or(i32::MAX / MS_PER_FARE);
        vec![CostDelta { edge: BUS_EDGE, delta_ms: fare.saturating_mul(MS_PER_FARE) }]
    }

    fn ui_action(&self, host: &mut dyn SimHost, e: &mut UiActionEvent) {
        if e.id != format!("{PANEL}/raise") {
            return;
        }
        let mut state = State::read(host);
        if let Some((_, base)) = state.fares.iter_mut().find(|(mode, _)| *mode == BUS) {
            *base += 1;
        }
        Self::show(host, &state);
        state.write(host);
    }

    fn query_lines(&self, view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        let state = State::read(view);
        let line =
            |label: &str, value: String| QueryLine { section: "Transit".to_owned(), label: label.to_owned(), value };
        vec![
            line("Bus fare", format!("{} (base {})", state.now(BUS).unwrap_or(0), state.base(BUS).unwrap_or(0))),
            line("Riders", state.riders.to_string()),
        ]
    }
}

avenue_mod_api::export!(TransitAuthority);
