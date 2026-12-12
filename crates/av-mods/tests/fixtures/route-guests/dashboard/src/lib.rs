//! A dashboard for the proof: it observes committed routes (hook 76) and shows each one it received as a line of the
//! query tool (`QueryLines`), which is how the test reads back what it got. Read only: it never commands the city.

use std::sync::Mutex;

use avenue_mod_api::{Hook, Hooks, QueryEvent, QueryLine, Registrar, RouteCommittedEvent, SimHost, SimView};

#[derive(Default)]
pub struct Dashboard {
    /// Every committed route received, in order.
    seen: Mutex<Vec<RouteCommittedEvent>>,
}

impl Hooks for Dashboard {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RouteCommitted);
        r.subscribe(Hook::QueryLines);
    }

    fn route_committed(&self, _host: &mut dyn SimHost, e: &mut RouteCommittedEvent) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(*e);
        }
    }

    fn query_lines(&self, _view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        let Ok(seen) = self.seen.lock() else { return Vec::new() };
        seen.iter()
            .map(|e| QueryLine {
                section: "committed routes".to_owned(),
                label: format!("request {}", e.request),
                value: format!(
                    "city={} sequence={} system={} edges={} cost_ms={} transfers={}",
                    e.city, e.sequence, e.system.0, e.edges, e.cost_ms, e.transfers
                ),
            })
            .collect()
    }
}

avenue_mod_api::export!(Dashboard);
