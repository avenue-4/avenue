//! Creates data sources for sound IDs from the registered sample segments.
//! Adding a definition first removes any existing entry for `key`, then appends the group parsed from `string` (truncated to 32 bits). Removal later matches against these parsed values.
//! Creation walks the groups in order and stops at the first one whose segment has type ID `0x2026960B` with the matching group and id.
//! It then tries XA, `UTalk` and WAV sources in that order and keeps the first whose `DataIsValid()` is true. The others are closed and dropped, and the kept one is returned.

use std::cell::RefCell;
use std::rc::Rc;

use crate::com::Object;
use crate::gzsound::datasource::utalk::SndSegmentDataSourceUTalk;
use crate::gzsound::datasource::wav::SndSegmentWavDataSource;
use crate::gzsound::datasource::xa::SndSegmentDataSourceXA;
use crate::ids;
use crate::interfaces::{SndDataSource, SndDataSourceCreator};
use crate::resources;

pub struct SndSegmentDataSourceCreator {
    /// f18: groups, in insertion order.
    groups: RefCell<Vec<u32>>,
}

impl SndSegmentDataSourceCreator {
    /// Creation entry point, registered under class ID `-601918506`.
    pub fn new() -> Rc<Self> {
        Rc::new(SndSegmentDataSourceCreator { groups: RefCell::new(Vec::new()) })
    }

    /// The registered groups (diagnostics).
    pub fn groups(&self) -> Vec<u32> {
        self.groups.borrow().clone()
    }
}

impl Object for SndSegmentDataSourceCreator {
    framework::interfaces! { SndSegmentDataSourceCreator {
        dyn Object,
        dyn SndDataSourceCreator,
    } }
}

impl SndDataSourceCreator for SndSegmentDataSourceCreator {
    fn create_snd_data_source(
        &self,
        id: u32,
        _a3: u32,
        _variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndDataSource>> {
        let groups = self.groups.borrow().clone();
        let group = groups.into_iter().find(|&g| resources::exists(&resources::key(ids::TYPE_SOUND, g, id)))?;
        let xa = SndSegmentDataSourceXA::new(ids::TYPE_SOUND, group, id);
        if xa.data_is_valid() {
            return Some(xa);
        }
        xa.close();
        drop(xa);
        let ut = SndSegmentDataSourceUTalk::new(ids::TYPE_SOUND, group, id);
        if ut.data_is_valid() {
            return Some(ut);
        }
        ut.close();
        drop(ut);
        let wav = SndSegmentWavDataSource::new(ids::TYPE_SOUND, group, id);
        if wav.data_is_valid() {
            return Some(wav);
        }
        wav.close();
        None
    }

    fn add_snd_data_source_def(&self, group: u32, def: &str) -> bool {
        self.remove_snd_data_source_def(group);
        self.groups.borrow_mut().push(crate::rzutil::convert_to_uint32(def));
        true
    }

    fn remove_snd_data_source_def(&self, group: u32) -> bool {
        let mut g = self.groups.borrow_mut();
        if let Some(i) = g.iter().position(|&x| x == group) {
            g.remove(i);
        }
        true
    }
}
