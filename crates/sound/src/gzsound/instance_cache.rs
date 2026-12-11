//! Maps each object id to the list of sound instance ids playing for that object.
//! Deliberate quirks kept for fidelity: removing an instance erases the first instance recorded for the object, whatever `instance` id is passed. The existence check only reports whether the object has any instance at all.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::com::Object;
use crate::ids;

pub struct SndInstanceCache {
    /// f10: `std::map`<uint32, ilist<uint32>*>.
    objects: RefCell<BTreeMap<u32, Vec<u32>>>,
}

impl SndInstanceCache {
    /// Creates a new cache, returned as a shared `Rc` handle.
    pub fn new() -> Rc<Self> {
        Rc::new(SndInstanceCache { objects: RefCell::new(BTreeMap::new()) })
    }

    /// `AddObject`: creates an empty list (no-op when present). Returns true.
    pub fn add_object(&self, obj: u32) -> bool {
        self.objects.borrow_mut().entry(obj).or_default();
        true
    }

    /// `RemoveObject`: returns true.
    pub fn remove_object(&self, obj: u32) -> bool {
        self.objects.borrow_mut().remove(&obj);
        true
    }

    pub fn has_object(&self, obj: u32) -> bool {
        self.objects.borrow().contains_key(&obj)
    }

    /// `AddInstance`: creates the object when needed and appends `inst`
    /// unless already in its list. Returns true.
    pub fn add_instance(&self, obj: u32, inst: u32) -> bool {
        let mut m = self.objects.borrow_mut();
        let list = m.entry(obj).or_default();
        if !list.contains(&inst) {
            list.push(inst);
        }
        true
    }

    /// RemoveInstance(obj, _inst): erases the first instance of `obj`.
    /// False only when the object is unknown.
    pub fn remove_instance(&self, obj: u32, _inst: u32) -> bool {
        let mut m = self.objects.borrow_mut();
        match m.get_mut(&obj) {
            None => false,
            Some(list) => {
                if !list.is_empty() {
                    list.remove(0);
                }
                true
            }
        }
    }

    /// HasInstance(obj, _inst): whether `obj` has any instance.
    pub fn has_instance(&self, obj: u32, _inst: u32) -> bool {
        self.objects.borrow().get(&obj).is_some_and(|l| !l.is_empty())
    }

    /// `GetObjectInstanceIdList`.
    pub fn get_object_instance_id_list(&self, obj: u32) -> Option<Vec<u32>> {
        self.objects.borrow().get(&obj).cloned()
    }

    /// RemoveAllInstances(inst): erases the first occurrence of `inst` from
    /// every object's list. Returns true.
    pub fn remove_all_instances(&self, inst: u32) -> bool {
        for list in self.objects.borrow_mut().values_mut() {
            if let Some(i) = list.iter().position(|&x| x == inst) {
                list.remove(i);
            }
        }
        true
    }

    /// FindFirstObjectFromInstance(inst, &obj): first object (ascending id)
    /// whose list holds `inst`.
    pub fn find_first_object_from_instance(&self, inst: u32) -> Option<u32> {
        self.objects.borrow().iter().find(|(_, l)| l.contains(&inst)).map(|(k, _)| *k)
    }
}

impl Object for SndInstanceCache {
    framework::interfaces! { SndInstanceCache {
        dyn Object,
        id ids::IID_IGZSNDINSTANCECACHE => |s| s.clone() as framework::DynObj,
    } }
}

crate::concrete_face!(SndInstanceCache = ids::IID_IGZSNDINSTANCECACHE);
