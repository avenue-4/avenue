//! The sites: one method on `Mods` per hook, and the five loops that combine the answers of the subscribers (every
//! one for a notice and a collection, up to the first `Cancel` for a cancellable, up to the first `Some` for a
//! replacement, every list joined for a gather). Mods are called in load order and each mod's commands leave before the next mod is called.
//! A loop walks only the hook's subscribers ([`super::site_index`]), so a hot hook costs nothing per idle mod; the list
//! is fixed for the whole dispatch, and a mod switched off on the way is skipped by its status, then dropped from the
//! lists by the rebuild after the loop.

use avenue_mod_api::{
    AgentAnswer, CameraInputEvent, CarInstance, CheatCodeEvent, CommuteTripEvent, DayEvent, EdgeDensityEvent,
    EventAction, Flow, Hook, Hooks, JobDoneEvent, KeyEvent, MonthEvent, MouseInputEvent, PlaceLotEvent,
    ScriptCommandEvent, SystemAgentEvent, SystemId, SystemMessageEvent, SystemStepEvent, TickEvent, TrafficDrawEvent,
    TrafficFrameEvent, TrafficNetworkEvent, TripGoalCostEvent, UiActionEvent, VehicleDespawnEvent, VehiclePathEvent,
    VehicleReleaseEvent, VehicleSpawnEvent, Wire,
};
use avenue_mod_api::{
    BridgeSpanEvent, BudgetRecalculatingEvent, CitySavedEvent, CliCommandEvent, Command, ConfirmAnsweredEvent,
    ReceiptReason, RegionButtonEvent,
};
use avenue_mod_api::{
    BudgetClosedEvent, BuildMenuEvent, BuildingPlacedEvent, ConflictAnswer, DisasterEvent, ExemplarLoadedEvent,
    GrowthCandidateEvent, LotEvent, MenuEdit, Money, NetworkChangedEvent, NetworkTilePairEvent,
    OrdinanceAvailableEvent, OrdinanceChangedEvent, OrdinanceMonthlyEvent, PairAnswer, PlacementConflictEvent,
    PropertyEdit, QueryEvent, QueryLine, ResourceEvent, ZoneChangedEvent,
};
use avenue_mod_api::{CostDelta, MAX_COST_DELTAS, RouteCommittedEvent, RouteCostTransformEvent};
use avenue_mod_api::{EdgeTableEvent, MAX_MAP_COLOURS, MapColour, TransportMapPaletteEvent};

use super::batch::BATCH_BYTES;
use super::commands::push_refusal;
use super::host::{DrawHostImpl, SimHostImpl};
use super::mods::{Instance, Mods};
use super::state::Disabled;
use super::ui::UiInput;
use super::{EventWire, call_draw, call_sim, disable, flush_mod, may_call};
use crate::id::ModId;
use crate::site::CliRefusal;
use crate::world::{Order, WorldView};

/// The most items one mod's answer to a gather hook may hold.
pub const GATHER_ITEMS: usize = 256;

/// Why one mod's cost adjustments break the list rules: over the cap, or not strictly ascending by edge.
fn malformed_costs(deltas: &[CostDelta]) -> Option<String> {
    if deltas.len() > MAX_COST_DELTAS {
        return Some(format!("{} adjustments are over the cap of {MAX_COST_DELTAS}", deltas.len()));
    }
    deltas.windows(2).find(|pair| pair[0].edge >= pair[1].edge).map(|pair| {
        if pair[0].edge == pair[1].edge {
            format!("they name edge {} twice", pair[0].edge)
        } else {
            format!("they are not sorted by edge (edge {} before edge {})", pair[0].edge, pair[1].edge)
        }
    })
}

/// Reads a hook's answer from the bytes a wasm guest returned; no bytes is the hook's default.
fn decode_answer<A: Wire>(bytes: &[u8]) -> Option<A> {
    if bytes.is_empty() {
        return None;
    }
    let mut input = bytes;
    A::decode(&mut input).ok()
}

impl Mods {
    /// Every subscriber, in load order. A mod that takes the hook's events gathered gets this one at its next flush.
    pub(super) fn notice<E: Wire>(
        &mut self,
        world: &dyn WorldView,
        hook: Hook,
        event: &mut E,
        out: &mut Vec<Order>,
        native: impl Fn(&dyn Hooks, &mut SimHostImpl<'_>, &mut E),
    ) {
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) {
                continue;
            }
            if loaded.gathers(hook) {
                if loaded.is_active() {
                    // A batch always fits the guest's inbox: a full one leaves before the next event joins.
                    if self.session.mailbox.bytes_of(key) >= BATCH_BYTES {
                        flush_mod(&mut self.session, key, loaded, world, out);
                    }
                    self.session.mailbox.push(key, hook, wire.encoded(&*event));
                }
                continue;
            }
            if !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let mutable = matches!(loaded.instance, Instance::Native(_));
            let input = wire.input_for(loaded, &*event);
            call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| native(hooks, host, &mut *event),
                |_| (),
            );
            // A native mod may have changed the event: a later guest gets it as it is now.
            if mutable {
                wire.invalidate();
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
    }

    /// Up to the first `Cancel`.
    pub(super) fn cancellable<E: Wire>(
        &mut self,
        world: &dyn WorldView,
        hook: Hook,
        event: &mut E,
        out: &mut Vec<Order>,
        native: impl Fn(&dyn Hooks, &mut SimHostImpl<'_>, &mut E) -> Flow,
    ) -> Flow {
        let mut result = Flow::Continue;
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let mutable = matches!(loaded.instance, Instance::Native(_));
            let input = wire.input_for(loaded, &*event);
            let answer = call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| native(hooks, host, &mut *event),
                |bytes| decode_answer::<Flow>(bytes).unwrap_or(Flow::Continue),
            );
            if mutable {
                wire.invalidate();
            }
            if answer == Some(Flow::Cancel) {
                result = Flow::Cancel;
                break;
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        result
    }

    /// Up to the first `Some`. With an `owner`, only the mod that owns that system is asked.
    pub(super) fn replacement<E: Wire, A: Wire>(
        &mut self,
        world: &dyn WorldView,
        hook: Hook,
        owner: Option<SystemId>,
        event: &E,
        out: &mut Vec<Order>,
        native: impl Fn(&dyn Hooks, &mut SimHostImpl<'_>, &E) -> Option<A>,
    ) -> Option<A> {
        let mut result = None;
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            if owner.is_some_and(|system| !loaded.owned_systems.contains(&system)) {
                continue;
            }
            let input = wire.input_for(loaded, event);
            let answer = call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| native(hooks, host, event),
                |bytes| decode_answer::<A>(bytes),
            );
            if let Some(Some(value)) = answer {
                result = Some(value);
                break;
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        result
    }

    /// Every subscriber, while the city is drawn.
    fn collection<E: Wire>(
        &mut self,
        hook: Hook,
        event: &E,
        cars: &mut Vec<CarInstance>,
        native: impl Fn(&dyn Hooks, &mut DrawHostImpl<'_>, &E),
    ) {
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let input = wire.input_for(loaded, event);
            call_draw(
                &mut self.session,
                key,
                loaded,
                hook,
                input,
                cars,
                |hooks, host| native(hooks, host, event),
                |_| (),
            );
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
    }

    /// Every subscriber answers with a list; the lists are joined in load order. Each mod's list is cut at
    /// [`GATHER_ITEMS`]. No allocation happens unless a mod answers.
    fn gather<E: Wire, A: Wire>(
        &mut self,
        world: &dyn WorldView,
        hook: Hook,
        event: &E,
        out: &mut Vec<Order>,
        native: impl Fn(&dyn Hooks, &mut SimHostImpl<'_>, &E) -> Vec<A>,
    ) -> Vec<A> {
        let mut joined = Vec::new();
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let input = wire.input_for(loaded, event);
            let answer = call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| native(hooks, host, event),
                |bytes| decode_answer::<Vec<A>>(bytes).unwrap_or_default(),
            );
            if let Some(mut items) = answer {
                if items.len() > GATHER_ITEMS {
                    loaded.push_log(format!(
                        "{}: {} answers are over the cap of {GATHER_ITEMS}; the rest were dropped",
                        hook.name(),
                        items.len()
                    ));
                    items.truncate(GATHER_ITEMS);
                }
                joined.append(&mut items);
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        joined
    }

    /// The transport map builds its palette: every subscriber's colours with its id, in load order, each list cut
    /// at [`MAX_MAP_COLOURS`]. A gather whose answers stay apart, so the host can merge them per network and name
    /// both mods when two style the same one.
    pub fn transport_map_palette(
        &mut self,
        world: &dyn WorldView,
        event: &TransportMapPaletteEvent,
        out: &mut Vec<Order>,
    ) -> Vec<(ModId, Vec<MapColour>)> {
        let hook = Hook::TransportMapPalette;
        let mut answers = Vec::new();
        if !self.wants(hook) {
            return answers;
        }
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let input = wire.input_for(loaded, event);
            let answer = call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| hooks.transport_map_palette(&*host, event),
                |bytes| decode_answer::<Vec<MapColour>>(bytes).unwrap_or_default(),
            );
            if let Some(mut colours) = answer.filter(|colours| !colours.is_empty()) {
                if colours.len() > MAX_MAP_COLOURS {
                    loaded.push_log(format!(
                        "{}: {} colours are over the cap of {MAX_MAP_COLOURS}; the rest were dropped",
                        hook.name(),
                        colours.len()
                    ));
                    colours.truncate(MAX_MAP_COLOURS);
                }
                answers.push((loaded.id.clone(), colours));
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        answers
    }

    /// A route slot publishes a new inputs revision (hook 77, on the game thread): every subscriber's cost adjustments
    /// with its id, in load order, unmerged. A list that is not sorted by edge with each edge once, or that holds more
    /// than [`MAX_COST_DELTAS`], is refused whole with a line in the mod's log. The host composes the lists against
    /// the published costs. Empty, and the event never read, when no running mod listens.
    pub fn route_cost_transform(
        &mut self,
        world: &dyn WorldView,
        event: &RouteCostTransformEvent,
        out: &mut Vec<Order>,
    ) -> Vec<(ModId, Vec<CostDelta>)> {
        let hook = Hook::RouteCostTransform;
        let mut answers = Vec::new();
        if !self.wants(hook) {
            return answers;
        }
        let mut wire = EventWire::take(&mut self.session);
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) || !may_call(&self.session, loaded, Some(hook)) {
                continue;
            }
            let input = wire.input_for(loaded, event);
            let answer = call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                input,
                out,
                |hooks, host| hooks.route_cost_transform(&*host, event),
                |bytes| decode_answer::<Vec<CostDelta>>(bytes).unwrap_or_default(),
            );
            let Some(deltas) = answer.filter(|deltas| !deltas.is_empty()) else { continue };
            match malformed_costs(&deltas) {
                Some(why) => loaded.push_log(format!("{}: the adjustments were refused: {why}", hook.name())),
                None => answers.push((loaded.id.clone(), deltas)),
            }
        }
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        answers
    }

    /// A route a slot's provider answered was committed (hook 76): the notice to every subscriber, in load order.
    pub fn notify_route_committed(
        &mut self,
        world: &dyn WorldView,
        event: &mut RouteCommittedEvent,
        out: &mut Vec<Order>,
    ) {
        if self.wants(Hook::RouteCommitted) {
            self.notice(world, Hook::RouteCommitted, event, out, |hooks, host, e| hooks.route_committed(host, e));
        }
    }

    /// The plugin index is built and no city is open yet: `PluginsLoaded` to every subscriber. The only time
    /// `ResourceCommand::PatchExemplar` is taken.
    pub fn notify_plugins_loaded(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::PluginsLoaded, out);
    }

    /// `NetworkChanged` to every subscriber. (`Mods::network_changed` is the call of the network Parts.)
    pub fn notify_network_changed(
        &mut self,
        world: &dyn WorldView,
        event: &mut NetworkChangedEvent,
        out: &mut Vec<Order>,
    ) {
        if self.wants(Hook::NetworkChanged) {
            self.notice(world, Hook::NetworkChanged, event, out, |hooks, host, e| hooks.network_changed(host, e));
        }
    }

    /// The region screen opened.
    pub fn notify_region_opened(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::RegionOpened, out);
    }

    /// The region screen is about to close.
    pub fn notify_region_closed(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::RegionClosed, out);
    }

    /// The city is open and its simulation restored (after `CityOpened`, once the city's own init ran): `CityReady` to
    /// every subscriber, native or wasm, in load order. Never raised in the region view, where no city is open.
    pub fn notify_city_ready(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CityReady, out);
    }

    /// A save finished, written or failed (`ok`): every mod's waiting notices first (as for every lifecycle hook, so
    /// the save's notice comes after what happened before it), then `CitySaved` to every subscriber.
    pub fn notify_city_saved(&mut self, world: &dyn WorldView, ok: bool, out: &mut Vec<Order>) {
        self.flush_notices(world, out);
        if self.wants(Hook::CitySaved) {
            let mut event = CitySavedEvent { ok };
            self.notice(world, Hook::CitySaved, &mut event, out, |hooks, host, e| hooks.city_saved(host, e));
        }
    }

    /// A lifecycle hook with no event (`Enabled`, `Disabling`, `CityOpened`, `CityReady`, `CityClosed`, `CitySaving`)
    /// to every subscriber, in load order.
    /// Every mod's waiting notices are delivered first, subscriber or not: a save collects what they did.
    pub(crate) fn lifecycle(&mut self, world: &dyn WorldView, hook: Hook, out: &mut Vec<Order>) {
        self.flush_notices(world, out);
        if !self.wants(hook) {
            return;
        }
        for &key in self.site_index.hook(hook) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(hook) {
                continue;
            }
            call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(hook),
                &[],
                out,
                |hooks, host| match hook {
                    Hook::Enabled => hooks.enabled(host),
                    Hook::Disabling => hooks.disabling(host),
                    Hook::CityOpened => hooks.city_opened(host),
                    Hook::CityReady => hooks.city_ready(host),
                    Hook::CityClosed => hooks.city_closed(host),
                    Hook::CitySaving => hooks.city_saving(host),
                    Hook::CitySaveBegin => hooks.city_save_begin(host),
                    Hook::CitySaveEnd => hooks.city_save_end(host),
                    Hook::PluginsLoaded => hooks.plugins_loaded(host),
                    Hook::RegionOpened => hooks.region_opened(host),
                    Hook::RegionClosed => hooks.region_closed(host),
                    _ => {}
                },
                |_| (),
            );
        }
        self.refresh_if_dirty();
    }

    /// Delivers `Enabled` to every loaded mod that subscribes to it, in load order, and publishes the rules they set.
    /// Called once when the game finishes booting its enabled mods so boot-time rules (`MaxRegionUnits`,
    /// `PluginScan`, `ExemplarPatching`) and render hints take effect before resource and region loading.
    pub fn notify_enabled(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::Enabled, out);
        self.publish_rules();
    }

    /// A city was opened: `CityOpened` to every subscriber, after its records were read (`city_opened`).
    pub fn notify_city_opened(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CityOpened, out);
    }

    /// The city is about to be closed: `CityClosed` to every subscriber, before its state is dropped (`city_closed`).
    pub fn notify_city_closed(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CityClosed, out);
    }

    /// The city is about to be saved: `CitySaving` to every subscriber, so their attachment commands land before the
    /// records are collected (`city_saving`).
    pub fn notify_city_saving(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CitySaving, out);
    }

    /// A save starts, before the preview image is taken: `CitySaveBegin` to every subscriber (a camera mod can put
    /// the camera where the preview should come from). This exists only in Avenue; the original game has no mod
    /// API.
    pub fn notify_city_save_begin(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CitySaveBegin, out);
    }

    /// The save is done: `CitySaveEnd` to every subscriber.
    pub fn notify_city_save_end(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.lifecycle(world, Hook::CitySaveEnd, out);
    }

    /// A mouse event over the city view, to every `MouseInput` subscriber in load order up to the first `Consume`.
    pub fn mouse_input(
        &mut self,
        world: &dyn WorldView,
        event: &mut MouseInputEvent,
        out: &mut Vec<Order>,
    ) -> EventAction {
        if !self.wants(Hook::MouseInput) {
            return EventAction::Pass;
        }
        self.cancellable(world, Hook::MouseInput, event, out, |hooks, host, e| hooks.mouse_input(host, e).into()).into()
    }

    /// A cheat code typed in the game's cheat box: `CheatCode` to the mod that registered it (`CheatCommand::Register`),
    /// with the code as registered and the rest of the line as `args`. `false` when no mod registered the code, so the
    /// game handles the line as usual.
    pub fn cheat_code(&mut self, world: &dyn WorldView, line: &str, out: &mut Vec<Order>) -> bool {
        let line = line.trim();
        let (typed, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let Some(cheat) = self.session.ui.cheat_owner(typed) else { return false };
        let owner = cheat.owner.clone();
        let mut event = CheatCodeEvent { code: cheat.spec.code.clone(), args: args.trim().to_owned() };
        self.notice_one(world, owner.as_str(), Hook::CheatCode, &mut event, out, |hooks, host, e| {
            hooks.cheat_code(host, e);
        });
        true
    }

    /// The player used a UI element a mod registered: `UiAction` to that mod only. `false` when no running mod by that
    /// id subscribes to `UiAction`.
    pub fn ui_action_to(
        &mut self,
        world: &dyn WorldView,
        owner: &str,
        event: &mut UiActionEvent,
        out: &mut Vec<Order>,
    ) -> bool {
        event.scope = self.session.scope;
        self.notice_one(world, owner, Hook::UiAction, event, out, |hooks, host, e| hooks.ui_action(host, e))
    }

    /// The player used an element of `owner`'s in-game UI: the host's copy is updated (`UiState::input`), then the
    /// owner gets its `UiAction`. `false`, with nothing changed, when the owner has no such element; `true` also
    /// when the element is there but its owner does not listen to `UiAction` (a panel still closes).
    pub fn ui_input(&mut self, world: &dyn WorldView, owner: &ModId, input: &UiInput, out: &mut Vec<Order>) -> bool {
        let Some(mut event) = self.session.ui.input(owner, input) else { return false };
        self.ui_action_to(world, owner.as_str(), &mut event, out);
        true
    }

    /// A key went down that no mod's `Key` hook cancelled: the key binding registered for exactly this key and these
    /// modifiers, if any, fires its `UiAction`. `false` when no binding matches.
    pub fn keybinding_pressed(
        &mut self,
        world: &dyn WorldView,
        key: u32,
        modifiers: u32,
        out: &mut Vec<Order>,
    ) -> bool {
        let Some(binding) = self.session.ui.keybinding_for(key, modifiers) else { return false };
        let (owner, input) = (binding.owner.clone(), UiInput::Keybinding { id: binding.spec.id.clone() });
        self.ui_input(world, &owner, &input, out)
    }

    /// The player pressed `owner`'s region button `event.id`: `RegionButtonPressed` to that mod only. `false`, with
    /// nobody called, when `owner` has no such button the player can press (none registered under that id, the button
    /// is disabled, or it is another mod's), or when the owner is not running or does not listen.
    pub fn region_button_pressed_to(
        &mut self,
        world: &dyn WorldView,
        owner: &str,
        event: &mut RegionButtonEvent,
        out: &mut Vec<Order>,
    ) -> bool {
        if !self.session.ui.has_region_button(owner, &event.id) {
            return false;
        }
        let native = |hooks: &dyn Hooks, host: &mut SimHostImpl<'_>, e: &mut RegionButtonEvent| {
            hooks.region_button_pressed(host, e);
        };
        self.notice_one(world, owner, Hook::RegionButtonPressed, event, out, native)
    }

    /// The player answered `owner`'s question `event.id`: the question leaves the pending list first, so it is
    /// answered once, then `ConfirmAnswered` goes to that mod only. `false`, with nobody called, when no such question
    /// of `owner` is waiting (already answered, dropped as the oldest, or another mod's).
    pub fn confirm_answered_to(
        &mut self,
        world: &dyn WorldView,
        owner: &str,
        event: &mut ConfirmAnsweredEvent,
        out: &mut Vec<Order>,
    ) -> bool {
        if !self.session.ui.answer_confirm(owner, &event.id) {
            return false;
        }
        let native = |hooks: &dyn Hooks, host: &mut SimHostImpl<'_>, e: &mut ConfirmAnsweredEvent| {
            hooks.confirm_answered(host, e);
        };
        self.notice_one(world, owner, Hook::ConfirmAnswered, event, out, native);
        true
    }

    /// `avenue --mod-run <owner> [args]`: `CliCommand` to that mod only, whose answer is the exit code. A
    /// single-owner replacement: the refusal says why no code came back (see [`CliRefusal`]).
    ///
    /// # Errors
    /// `NotRunning` when no running mod has the id, `NotSubscribed` when it does not listen to `CliCommand`,
    /// `Declined` when it answers nothing, `Faulted` when its call failed (cut, or a native panic).
    pub fn cli_command_to(
        &mut self,
        world: &dyn WorldView,
        owner: &str,
        event: &CliCommandEvent,
        out: &mut Vec<Order>,
    ) -> Result<i32, CliRefusal> {
        let Some(key) = self.key_of(owner) else { return Err(CliRefusal::NotRunning) };
        let Some(loaded) = self.loaded.get_mut(key) else { return Err(CliRefusal::NotRunning) };
        if !may_call(&self.session, loaded, Some(Hook::CliCommand)) {
            return Err(CliRefusal::NotRunning);
        }
        if !loaded.registration.subscribed.contains(Hook::CliCommand) {
            return Err(CliRefusal::NotSubscribed);
        }
        self.session.counters.visited += 1;
        let mut wire = EventWire::take(&mut self.session);
        let input = wire.input_for(loaded, event);
        let answer = call_sim(
            &mut self.session,
            key,
            loaded,
            world,
            Some(Hook::CliCommand),
            input,
            out,
            |hooks, host| hooks.cli_command(host, event),
            |bytes| decode_answer::<i32>(bytes),
        );
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        match answer {
            Some(Some(code)) => Ok(code),
            Some(None) => Err(CliRefusal::Declined),
            None => Err(CliRefusal::Faulted),
        }
    }

    /// The game refused `owner`'s `command` for a typed `reason` after the mod's call ended (a save request dropped by
    /// the cooldown, a founding of a founded city, a city command with no city open): the sender gets a
    /// `CommandReceipt` with system 0 and the command's op id after the next step, when it listens to
    /// `CommandReceipt`; otherwise nothing changes.
    pub fn refuse_command(&mut self, owner: &str, command: &Command, reason: ReceiptReason) {
        let Some(key) = self.key_of(owner) else { return };
        if let Some(loaded) = self.loaded.get_mut(key) {
            push_refusal(loaded, command, reason);
        }
    }

    /// One notice to one mod, by id; `false` when it is not loaded or does not subscribe to the hook.
    fn notice_one<E: Wire>(
        &mut self,
        world: &dyn WorldView,
        owner: &str,
        hook: Hook,
        event: &mut E,
        out: &mut Vec<Order>,
        native: impl Fn(&dyn Hooks, &mut SimHostImpl<'_>, &mut E),
    ) -> bool {
        let Some(key) = self.key_of(owner) else { return false };
        let Some(loaded) = self.loaded.get_mut(key) else { return false };
        self.session.counters.visited += 1;
        if !loaded.registration.subscribed.contains(hook) {
            return false;
        }
        let mut wire = EventWire::take(&mut self.session);
        let input = wire.input_for(loaded, &*event);
        let ran = call_sim(
            &mut self.session,
            key,
            loaded,
            world,
            Some(hook),
            input,
            out,
            |hooks, host| native(hooks, host, &mut *event),
            |_| (),
        );
        wire.put_back(&mut self.session);
        self.refresh_if_dirty();
        ran.is_some()
    }

    /// One pass of the simulator's tick: the previous step's charges are checked against the shares, the due
    /// jobs are delivered, the `Tick` subscribers run, then each system step.
    pub fn tick(&mut self, world: &dyn WorldView, event: &mut TickEvent, step_budget_ms: f32, out: &mut Vec<Order>) {
        if self.order.is_empty() {
            return;
        }
        self.settle_step(step_budget_ms);
        self.publish_rules();
        self.session.step += 1;
        // The notices of the previous tick come before anything of this one.
        self.flush_notices(world, out);
        self.deliver_jobs(world, out);
        self.session.flush_pending(out);
        if self.wants(Hook::Tick) {
            self.notice(world, Hook::Tick, event, out, |hooks, host, e| hooks.tick(host, e));
        }
        self.step_systems(world, event, out);
    }

    /// Delivers every mod's waiting notices (the batchable ones a batching guest gathers), in load order: the whole
    /// order, not a subscriber list, since any mod may have mail. Each tick
    /// starts with it and every lifecycle hook too; the game also calls it once a frame while the sim is paused, so
    /// a paused city's notices are not held back until it runs again.
    pub fn flush_notices(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        if self.session.mailbox.is_empty() {
            return;
        }
        for at in 0..self.order.len() {
            let key = self.order[at];
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            flush_mod(&mut self.session, key, loaded, world, out);
        }
        // What is left belongs to loads that are gone.
        self.session.mailbox.clear();
        self.refresh_if_dirty();
    }

    /// The results of the jobs that are due, each as a `JobDone` call to the mod that spawned it.
    pub(super) fn deliver_jobs(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        for due in self.session.jobs.take_due(self.session.step, self.session.timing) {
            let key = due.pending.owner;
            // A job whose mod was unloaded since it was spawned finds no mod: the stale key reaches nothing.
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if loaded.is_disabled() {
                continue;
            }
            let output = match due.outcome {
                Ok(output) => output,
                Err(message) => {
                    disable(&mut self.session, key, loaded, Disabled::JobFailed(message));
                    continue;
                }
            };
            if due.late_ticks > 0 {
                loaded.stats.late_jobs = loaded.stats.late_jobs.saturating_add(1);
                loaded.stats.late_ticks = loaded.stats.late_ticks.saturating_add(due.late_ticks);
            }
            if !loaded.registration.subscribed.contains(Hook::JobDone) {
                continue;
            }
            let mut event =
                JobDoneEvent { job: due.pending.id, kind: due.pending.kind, output, late_ticks: due.late_ticks };
            let mut wire = EventWire::take(&mut self.session);
            let input = wire.input_for(loaded, &event);
            call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(Hook::JobDone),
                input,
                out,
                |hooks, host| hooks.job_done(host, &mut event),
                |_| (),
            );
            wire.put_back(&mut self.session);
        }
        self.refresh_if_dirty();
    }

    /// For each mod in load order, each system it owns in declaration order: one `SystemStep`.
    fn step_systems(&mut self, world: &dyn WorldView, tick: &TickEvent, out: &mut Vec<Order>) {
        for &key in self.site_index.hook(Hook::SystemStep) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.registration.subscribed.contains(Hook::SystemStep) {
                continue;
            }
            // A call can disable the mod or change its systems, so the list is read afresh on every turn.
            let mut slot = 0;
            while let Some(&system) = loaded.stepped_systems.get(slot) {
                slot += 1;
                if loaded.is_disabled() {
                    break;
                }
                let mut event = SystemStepEvent { system, date: tick.date };
                let mut wire = EventWire::take(&mut self.session);
                let input = wire.input_for(loaded, &event);
                call_sim(
                    &mut self.session,
                    key,
                    &mut *loaded,
                    world,
                    Some(Hook::SystemStep),
                    input,
                    out,
                    |hooks, host| hooks.system_step(host, &mut event),
                    |_| (),
                );
                wire.put_back(&mut self.session);
            }
        }
        self.deliver_receipts(world, out);
        self.refresh_if_dirty();
    }

    /// The receipts of the commands refused since the last step, each as a `CommandReceipt` call to its sender, in
    /// load order then in the order the commands were sent. A receipt for a command sent from this hook waits for the
    /// next step.
    fn deliver_receipts(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        for &key in self.site_index.hook(Hook::CommandReceipt) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if loaded.receipts.is_empty() {
                continue;
            }
            for mut event in std::mem::take(&mut loaded.receipts) {
                if loaded.is_disabled() || !loaded.registration.subscribed.contains(Hook::CommandReceipt) {
                    break;
                }
                let mut wire = EventWire::take(&mut self.session);
                let input = wire.input_for(loaded, &event);
                call_sim(
                    &mut self.session,
                    key,
                    &mut *loaded,
                    world,
                    Some(Hook::CommandReceipt),
                    input,
                    out,
                    |hooks, host| hooks.command_receipt(host, &mut event),
                    |_| (),
                );
                wire.put_back(&mut self.session);
            }
        }
    }
}

/// Writes the public method of each site: the `wants` test, then the loop of the site's kind. Each row is
/// `kind method Hook Event [=> Answer]`; `tick` is written by hand above.
macro_rules! sites {
    ($($kind:ident $name:ident $hook:ident $event:ident $(=> $answer:ty)?;)*) => {
        impl Mods {
            $( sites!(@$kind $name $hook $event $(=> $answer)?); )*
        }
    };
    (@notice $name:ident $hook:ident $event:ident) => {
        pub fn $name(&mut self, world: &dyn WorldView, event: &mut $event, out: &mut Vec<Order>) {
            if self.wants(Hook::$hook) {
                self.notice(world, Hook::$hook, event, out, |hooks, host, e| hooks.$name(host, e));
            }
        }
    };
    (@cancellable $name:ident $hook:ident $event:ident) => {
        pub fn $name(&mut self, world: &dyn WorldView, event: &mut $event, out: &mut Vec<Order>) -> Flow {
            if !self.wants(Hook::$hook) {
                return Flow::Continue;
            }
            self.cancellable(world, Hook::$hook, event, out, |hooks, host, e| hooks.$name(host, e))
        }
    };
    (@view $name:ident $hook:ident $event:ident => $answer:ty) => {
        pub fn $name(&mut self, world: &dyn WorldView, event: &$event) -> Option<$answer> {
            if !self.wants(Hook::$hook) {
                return None;
            }
            self.replacement(world, Hook::$hook, None, event, &mut Vec::new(), |hooks, host, e| {
                hooks.$name(&*host, e)
            })
        }
    };
    (@system $name:ident $hook:ident $event:ident => $answer:ty) => {
        pub fn $name(
            &mut self,
            world: &dyn WorldView,
            event: &$event,
            out: &mut Vec<Order>,
        ) -> Option<$answer> {
            if !self.wants(Hook::$hook) {
                return None;
            }
            self.replacement(world, Hook::$hook, Some(event.system), event, out, |hooks, host, e| {
                hooks.$name(host, e)
            })
        }
    };
    // The v0.2 view sites take `out`: a call may owe the game commands of the runtime's own (a mod switched off
    // gives the camera back) even though the hook itself cannot queue any.
    (@gather $name:ident $hook:ident $event:ident => $answer:ty) => {
        pub fn $name(&mut self, world: &dyn WorldView, event: &$event, out: &mut Vec<Order>) -> Vec<$answer> {
            if !self.wants(Hook::$hook) {
                return Vec::new();
            }
            self.gather(world, Hook::$hook, event, out, |hooks, host, e| hooks.$name(&*host, e))
        }
    };
    (@replace $name:ident $hook:ident $event:ident => $answer:ty) => {
        pub fn $name(
            &mut self,
            world: &dyn WorldView,
            event: &$event,
            out: &mut Vec<Order>,
        ) -> Option<$answer> {
            if !self.wants(Hook::$hook) {
                return None;
            }
            self.replacement(world, Hook::$hook, None, event, out, |hooks, host, e| hooks.$name(&*host, e))
        }
    };
    (@collection $name:ident $hook:ident $event:ident) => {
        pub fn $name(&mut self, event: &$event, cars: &mut Vec<CarInstance>) {
            if self.wants(Hook::$hook) {
                self.collection(Hook::$hook, event, cars, |hooks, host, e| hooks.$name(host, e));
            }
        }
    };
}

sites! {
    notice day_ready DayReady DayEvent;
    notice month Month MonthEvent;
    notice vehicle_despawn VehicleDespawn VehicleDespawnEvent;
    notice commute_trip CommuteTrip CommuteTripEvent;
    notice traffic_network TrafficNetwork TrafficNetworkEvent;
    notice budget_recalculating BudgetRecalculating BudgetRecalculatingEvent;
    cancellable place_lot PlaceLot PlaceLotEvent;
    cancellable vehicle_spawn VehicleSpawn VehicleSpawnEvent;
    cancellable vehicle_keep_alive VehicleKeepAlive VehicleReleaseEvent;
    cancellable script_command ScriptCommand ScriptCommandEvent;
    view edge_density EdgeDensity EdgeDensityEvent => f32;
    view edge_table EdgeTable EdgeTableEvent => [[u16; 4]; 4];
    view trip_goal_cost TripGoalCost TripGoalCostEvent => f32;
    view vehicle_path VehiclePath VehiclePathEvent => u32;
    view bridge_far_abutment BridgeFarAbutment BridgeSpanEvent => u32;
    system system_agent SystemAgent SystemAgentEvent => AgentAnswer;
    system system_message SystemMessage SystemMessageEvent => bool;
    notice camera_input CameraInput CameraInputEvent;
    notice ui_action UiAction UiActionEvent;
    cancellable key Key KeyEvent;
    collection traffic_frame TrafficFrame TrafficFrameEvent;
    collection traffic_draw TrafficDraw TrafficDrawEvent;
    notice lot_developed LotDeveloped LotEvent;
    notice lot_abandoned LotAbandoned LotEvent;
    notice lot_demolished LotDemolished LotEvent;
    notice building_placed BuildingPlaced BuildingPlacedEvent;
    notice zone_changed ZoneChanged ZoneChangedEvent;
    notice disaster_started DisasterStarted DisasterEvent;
    notice budget_closed BudgetClosed BudgetClosedEvent;
    notice ordinance_changed OrdinanceChanged OrdinanceChangedEvent;
    notice query_opened QueryOpened QueryEvent;
    cancellable growth_candidate GrowthCandidate GrowthCandidateEvent;
    gather query_lines QueryLines QueryEvent => QueryLine;
    gather build_menu_items BuildMenuItems BuildMenuEvent => MenuEdit;
    gather exemplar_loaded ExemplarLoaded ExemplarLoadedEvent => PropertyEdit;
    replace resource_override ResourceOverride ResourceEvent => Vec<u8>;
    replace ordinance_monthly OrdinanceMonthly OrdinanceMonthlyEvent => Money;
    replace ordinance_available OrdinanceAvailable OrdinanceAvailableEvent => bool;
    replace placement_conflict PlacementConflict PlacementConflictEvent => ConflictAnswer;
    replace network_tile_pair NetworkTilePair NetworkTilePairEvent => PairAnswer;
}
