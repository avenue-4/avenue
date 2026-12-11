//! The bulk bracket of `WorldEditCommand::BeginBulk` / `EndBulk`: the commands a mod queues between the two are
//! carried out together while the game defers its rebuilds, which then run once.
//!
//! The deferral is the one a converted city's first replay uses: the network lot manager only collects the cells its
//! messages name, the underground connections, traffic connections, growth capacities and terrain edits wait, and
//! the model maker holds its occupant operations; when the bracket closes the posted messages are delivered and every
//! deferred rebuild runs once. A bracket never outlives the commands of one drain: one a mod leaves open closes with
//! the last command queued. Deterministic runs carry the commands out one by one, as the game does without a bracket.

use av_iface::prelude::ctx;
use avenue_mod_api::{Command, WorldEditCommand};

/// The most delivery waves of the messages the bracket's commands posted.
const DELIVERY_WAVES: usize = 16;

/// A run of queued commands: carried out one by one, or together in a bracket.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Run<T> {
    One(T),
    Bracket(Vec<T>),
}

fn is_begin(command: &Command) -> bool {
    matches!(command, Command::WorldEdit(WorldEditCommand::BeginBulk))
}

fn is_end(command: &Command) -> bool {
    matches!(command, Command::WorldEdit(WorldEditCommand::EndBulk))
}

/// Splits the queue into runs. A `BeginBulk` opens a bracket that holds every command up to its owner's `EndBulk`
/// (or the end of the queue); the two markers themselves are dropped, and a second `BeginBulk` inside the bracket is
/// ignored. An `EndBulk` with no bracket open is a command of its own (it does nothing).
pub(super) fn runs<T>(queue: Vec<T>, part: impl Fn(&T) -> (&str, &Command)) -> Vec<Run<T>> {
    let mut runs = Vec::new();
    let mut open: Option<(String, Vec<T>)> = None;
    for item in queue {
        let (owner, command) = part(&item);
        match &mut open {
            Some((opener, held)) => {
                if is_end(command) && owner == opener.as_str() {
                    runs.push(Run::Bracket(std::mem::take(held)));
                    open = None;
                } else if !is_begin(command) {
                    held.push(item);
                }
            }
            None if is_begin(command) => open = Some((owner.to_owned(), Vec::new())),
            None => runs.push(Run::One(item)),
        }
    }
    if let Some((_, held)) = open {
        runs.push(Run::Bracket(held));
    }
    runs
}

/// Runs `commands` with the game's rebuilds deferred, then runs the deferred rebuilds once. In a deterministic run
/// it only runs them.
pub(super) fn deferred(commands: impl FnOnce()) {
    if framework::clock::deterministic() {
        commands();
        return;
    }
    let mut hold = Hold::start();
    let collected = av_networks::network_lot::with_giant_replay_defer_network_lots(|| {
        av_networks::underground_connection_occupant::with_giant_replay_defer_underground_connections(|| {
            av_sim::traffic_simulator::with_giant_replay_defer_traffic_connections(|| {
                av_sim::growth_developer::with_giant_replay_defer_growth_capacity(|| {
                    av_terrain::terrain::with_giant_replay_defer_terrain(|| {
                        commands();
                        let collected = av_networks::network_lot::giant_replay_defer_network_lots();
                        if collected {
                            deliver_posted();
                        }
                        collected
                    })
                })
            })
        })
    });
    if collected {
        flush_network_lots();
    }
    hold.release();
}

/// Delivers the messages the commands posted, while the network lot manager only collects their cells.
fn deliver_posted() {
    let Some(ms2) = ctx().try_ms2() else { return };
    for _ in 0..DELIVERY_WAVES {
        if ms2.get_message_queue_size() == 0 {
            break;
        }
        ms2.on_tick(0);
    }
}

/// Updates every network cell the manager collected, once.
fn flush_network_lots() {
    let Some(manager) = ctx().try_city().and_then(|city| city.get_network_lot_manager()) else { return };
    if let Some(manager) = av_networks::network_lot::NetworkLotManager::concrete(&manager) {
        manager.flush_deferred_updates();
    }
}

/// What the bracket started holding back: the terrain's texture updates and the model maker's occupant operations.
/// Released when the bracket closes, or when it is dropped on the way out of a panicking command.
#[derive(Default)]
struct Hold {
    terrain: bool,
    model_maker: bool,
}

impl Hold {
    fn start() -> Hold {
        let mut hold = Hold::default();
        if let Some(terrain) = ctx().try_city().and_then(|city| city.get_terrain())
            && !terrain.is_accumulating_texture_updates()
        {
            terrain.start_accumulating_texture_updates();
            hold.terrain = true;
        }
        if let Some(mm) = model_maker() {
            mm.enable_deferred_occupant_operations(true);
            hold.model_maker = true;
        }
        hold
    }

    /// Runs what was held back once: terrain textures, growth capacities, traffic connections, model operations.
    fn release(&mut self) {
        if std::mem::take(&mut self.terrain)
            && let Some(terrain) = ctx().try_city().and_then(|city| city.get_terrain())
        {
            terrain.stop_accumulating_texture_updates();
        }
        av_sim::growth_developer::flush_deferred_max_capacities();
        if let Some(ts) = ctx().try_city().and_then(|city| city.get_traffic_simulator())
            && let Some(ts) = av_sim::traffic_simulator::TrafficSimulator::concrete(&ts)
        {
            ts.flush_deferred_connections();
        }
        if std::mem::take(&mut self.model_maker)
            && let Some(mm) = model_maker()
        {
            mm.enable_deferred_occupant_operations(false);
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if self.terrain || self.model_maker {
            self.release();
        }
    }
}

fn model_maker() -> Option<std::rc::Rc<av_render::model_maker::ModelMaker>> {
    av_render::model_background_loader::port_live_loader()
        .and_then(|loader| loader.try_borrow().ok().and_then(|b| b.model_maker.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use avenue_mod_api::{Command, RegionCommand, WorldEditCommand};

    fn item(owner: &str, command: Command) -> (String, Command) {
        (owner.to_owned(), command)
    }

    fn begin(owner: &str) -> (String, Command) {
        item(owner, Command::WorldEdit(WorldEditCommand::BeginBulk))
    }

    fn end(owner: &str) -> (String, Command) {
        item(owner, Command::WorldEdit(WorldEditCommand::EndBulk))
    }

    fn work(owner: &str, n: u32) -> (String, Command) {
        item(owner, Command::Region(RegionCommand::OpenCity { tile: [n, 0] }))
    }

    fn split(queue: Vec<(String, Command)>) -> Vec<Run<(String, Command)>> {
        runs(queue, |(owner, command)| (owner.as_str(), command))
    }

    /// Behaviour: the commands between a mod's `BeginBulk` and its `EndBulk` form one bracket, without the markers;
    /// the commands around it run one by one; another mod's `EndBulk` does not close it, a second `BeginBulk` is
    /// ignored, a bracket left open closes with the queue, and an `EndBulk` with no bracket is a command of its own.
    /// Why: port-only (docs/MODDING.md, world edits): a bracket holds the game's rebuilds until it closes, and must
    /// never hold them past the drain.
    #[test]
    fn a_bracket_holds_its_owners_commands_until_its_end() {
        let queue = vec![
            work("a", 1),
            begin("a"),
            work("a", 2),
            begin("a"),
            end("b"),
            work("b", 3),
            end("a"),
            work("a", 4),
            end("a"),
            begin("b"),
            work("b", 5),
        ];
        let expected = vec![
            Run::One(work("a", 1)),
            Run::Bracket(vec![work("a", 2), end("b"), work("b", 3)]),
            Run::One(work("a", 4)),
            Run::One(end("a")),
            Run::Bracket(vec![work("b", 5)]),
        ];
        assert_eq!(split(queue), expected);
        assert_eq!(split(vec![begin("a"), end("a")]), vec![Run::Bracket(Vec::new())]);
    }

    /// Behaviour: in a deterministic run the bracket's commands run, and nothing is deferred around them.
    /// Why: deterministic runs must repeat the game's own order; the deferral is a live-only speed-up.
    #[test]
    fn a_deterministic_bracket_only_runs_its_commands() {
        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        let mut ran = false;
        deferred(|| {
            ran = true;
            assert!(!av_networks::network_lot::giant_replay_defer_network_lots());
        });
        assert!(ran);
    }
}
