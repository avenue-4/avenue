//! Numeric decision sites (API 1.1): the game asks "what is the answer here?" with four integer arguments and its own
//! answer, and every running mod that declared the site may change it, in load order, each one seeing the answer of
//! the one before. A site no running mod declared costs one bit test ([`Mods::decision_mask`]).

use std::panic::{AssertUnwindSafe, catch_unwind};

use avenue_mod_api::DecisionSite;

use super::mods::{Instance, Mods};
use super::state::Disabled;
use super::{disable, panic_message};
use crate::wasm::CutCause;

impl Mods {
    /// The decision sites any running mod answers, site `n` at bit `n`: what a call site mirrors to skip a site no mod
    /// answers.
    #[must_use]
    pub fn decision_mask(&self) -> u64 {
        self.decisions.bits()
    }

    /// The answer at `site`, starting from the game's `current` and folded through every running mod that declared
    /// the site, in load order. A mod that panics or traps keeps the answer it was given and is switched off.
    pub fn decide(&mut self, site: DecisionSite, args: [i64; 4], current: i64) -> i64 {
        if !self.decisions.contains(site) {
            return current;
        }
        let mut answer = current;
        for &key in self.site_index.site(site) {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            self.session.counters.visited += 1;
            if !loaded.is_active() || !loaded.registration.decisions.contains(site) {
                continue;
            }
            let outcome = match &mut loaded.instance {
                Instance::Native(hooks) => {
                    let hooks = &**hooks;
                    catch_unwind(AssertUnwindSafe(|| hooks.decide(site, args, answer)))
                        .map_err(|payload| panic_message(&*payload))
                }
                Instance::Wasm { instance: guest, .. } => match guest.decide(u32::from(site.id()), args, answer) {
                    Ok(value) => Ok(value.unwrap_or(answer)),
                    Err(cut) => Err(match cut.cause {
                        CutCause::Fuel => "it ran out of fuel".to_owned(),
                        CutCause::Epoch => "it ran out of time".to_owned(),
                        CutCause::Trap(reason) => reason,
                    }),
                },
                Instance::Content => continue,
            };
            self.session.counters.decide_calls += 1;
            match outcome {
                Ok(value) => answer = value,
                Err(why) => {
                    disable(&mut self.session, key, loaded, Disabled::DecideFailed(why));
                    self.session.dirty = true;
                }
            }
        }
        self.refresh_if_dirty();
        answer
    }
}
