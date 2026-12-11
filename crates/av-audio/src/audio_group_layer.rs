//! Group layer of the audio scape: positions and instances are clustered into groups by distance, and the scape manager reads the group centres back to place ambient sounds.
//! Both lists only ever get pushed to the front and every walk starts at the first node, so a `VecDeque` with index 0 as the first node keeps that order.
//! A group's list holds instance ids (the map's unique keys) rather than instance pointers.
//! Releasing a layer or its lists drops the groups and instances outright instead of leaking them.
//! Releasing with a count below 2 would free the object; here the memory belongs to the owner's `Rc`, so only the return value (0) is kept.
//! Known quirk kept: a group created by `add_instance_to_group` does not hold the instance that created it (count 1, empty list, the instance's group left unset), so `remove_instance` on that instance panics.
//! Intersect adds groups to the list without counting them in the group count.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;
use framework::libcxx::UnorderedMap;

/// A `cGroup_SC4RH` shared between the layer's list and its instances' back pointers.
pub type GroupRef = Rc<RefCell<GroupRH>>;

/// Instance record: id, group, position, radius and the map that owns it.
#[derive(Clone, Debug)]
pub struct Instance {
    /// The key in the layer's map.
    pub id: u32,
    /// The group it was added to (null until the instance is added to a group).
    pub group: Option<GroupRef>,
    pub position: Vector3,
    pub radius: f32,
}

/// `cGroup_SC4RH` (56 B).
#[derive(Clone, Debug, Default)]
pub struct GroupRH {
    /// A list of instance ids, first node at index 0.
    pub instances: VecDeque<u32>,
    /// Positions and instances counted in the group.
    pub count: u32,
    /// The peak of `count` (Clear copies `count` here before zeroing it).
    pub max_count: u32,
    /// Centre (the first position or instance).
    pub center: Vector3,
    pub radius: f32,
    /// Set by Intersect on the groups of the other layer that already matched.
    pub matched: u32,
}

impl GroupRH {
    /// Inline construction used at the three call sites: empty list, count and peak both 1, flag clear.
    fn new_at(center: Vector3, radius: f32) -> Self {
        Self { instances: VecDeque::new(), count: 1, max_count: 1, center, radius, matched: 0 }
    }

    /// Adds an instance to the group: the instance points at the group, goes to the front of the list, and the count goes up. The peak tracks the highest count reached, as an unsigned value.
    pub fn add_instance(this: &GroupRef, inst: &mut Instance) {
        inst.group = Some(this.clone());
        let mut g = this.borrow_mut();
        g.instances.push_front(inst.id);
        g.count = g.count.wrapping_add(1);
        g.max_count = g.max_count.max(g.count);
    }

    /// Removes the first node holding the instance: it is unlinked, the instance's group is cleared and the count goes down. If the instance is not found, nothing happens.
    pub fn remove_instance(&mut self, inst: &mut Instance) {
        let Some(i) = self.instances.iter().position(|&id| id == inst.id) else { return };
        inst.group = None;
        self.instances.remove(i);
        self.count = self.count.wrapping_sub(1);
    }

    /// Clears the group: every instance in the list, first to last, is erased from its owning map and dropped. Then the peak becomes the count and the count is reset to 0.
    pub fn clear(&mut self, map: &mut UnorderedMap<u32, Instance>) {
        while let Some(id) = self.instances.pop_front() {
            map.remove(&id);
        }
        self.max_count = self.count;
        self.count = 0;
    }
}

/// cGroupLayer.
pub struct GroupLayer {
    pub instances: RefCell<UnorderedMap<u32, Instance>>,
    /// `len()` is the list size, first node at index 0.
    pub groups: RefCell<VecDeque<GroupRef>>,
    pub group_count: Cell<i32>,
    /// The radius of the groups made by the two add-to-group functions.
    pub radius: Cell<f32>,
}

/// Distance between a group centre and a point: `sqrtf(dz² + (dy² + dx²))` with d = centre - point, summed in that order.
fn group_distance(c: &Vector3, p: &Vector3) -> f32 {
    let dy = c.y - p.y;
    let dz = c.z - p.z;
    let dx = c.x - p.x;
    let a = dy * dy;
    let b = dz * dz;
    let e = dx * dx;
    let s = a + e;
    (b + s).sqrt()
}

impl GroupLayer {
    /// New layer with the given radius: count 0, empty map (max load factor 1.0), empty group list, group count 0.
    pub fn new(radius: f32) -> Rc<Self> {
        Rc::new(Self {
            instances: RefCell::new(UnorderedMap::new()),
            groups: RefCell::new(VecDeque::new()),
            group_count: Cell::new(0),
            radius: Cell::new(radius),
        })
    }

    /// Always succeeds.
    pub fn init(&self) -> bool {
        true
    }

    /// Clears all groups without keeping them, then always succeeds.
    pub fn shutdown(&self) -> bool {
        self.clear(false);
        true
    }

    /// Clears each group, first to last. Unless `keep_groups` is set, each group is also unlinked and dropped, decrementing the list length and the group count.
    pub fn clear(&self, keep_groups: bool) {
        let mut map = self.instances.borrow_mut();
        let mut groups = self.groups.borrow_mut();
        if keep_groups {
            for g in groups.iter() {
                g.borrow_mut().clear(&mut map);
            }
            return;
        }
        while let Some(g) = groups.pop_front() {
            g.borrow_mut().clear(&mut map);
            self.group_count.set(self.group_count.get().wrapping_sub(1));
        }
    }

    /// Unlinks and drops every group whose count is 0, decrementing the list length and the group count.
    pub fn clear_empty_groups(&self) {
        let mut groups = self.groups.borrow_mut();
        let before = groups.len();
        groups.retain(|g| g.borrow().count != 0);
        let removed = (before - groups.len()).trunc::<i32>();
        self.group_count.set(self.group_count.get().wrapping_sub(removed));
    }

    /// Inserts a position through `add_position_to_group`; always returns true.
    pub fn insert_position(&self, p: &Vector3, radius: f32) -> bool {
        self.add_position_to_group(p, radius);
        true
    }

    /// Adds a position: the first group from the front whose radius plus `radius` is greater than the distance counts the position (count and peak). If none matches, a new group is pushed to the front, centred on this position with the layer's radius.
    pub fn add_position_to_group(&self, p: &Vector3, radius: f32) {
        let mut groups = self.groups.borrow_mut();
        for g in groups.iter() {
            let mut g = g.borrow_mut();
            let d = group_distance(&g.center, p);
            if g.radius + radius > d {
                g.count = g.count.wrapping_add(1);
                g.max_count = g.max_count.max(g.count);
                return;
            }
        }
        groups.push_front(Rc::new(RefCell::new(GroupRH::new_at(*p, self.radius.get()))));
        self.group_count.set(self.group_count.get().wrapping_add(1));
    }

    /// Inserts an instance under an id: if the id is already in the map, returns false. Otherwise a new instance is stored in the map and placed in a group.
    pub fn insert_instance(&self, id: u32, p: &Vector3, radius: f32) -> bool {
        let mut map = self.instances.borrow_mut();
        if map.contains(&id) {
            return false;
        }
        map.insert(id, Instance { id, group: None, position: *p, radius });
        let inst = map.get_mut(&id).expect("just inserted");
        self.add_instance_to_group(inst);
        true
    }

    /// Adds an instance to a group like `add_position_to_group`, using the instance's radius. A matching group takes the instance via `AddInstance`. If none matches, a new group is pushed to the front, centred on the instance. Known quirk kept: the instance is not added to that new group.
    pub fn add_instance_to_group(&self, inst: &mut Instance) {
        let mut groups = self.groups.borrow_mut();
        for g in groups.iter() {
            let hit = {
                let gb = g.borrow();
                gb.radius + inst.radius > group_distance(&gb.center, &inst.position)
            };
            if hit {
                GroupRH::add_instance(g, inst);
                return;
            }
        }
        groups.push_front(Rc::new(RefCell::new(GroupRH::new_at(inst.position, self.radius.get()))));
        self.group_count.set(self.group_count.get().wrapping_add(1));
    }

    /// Removes an instance by id: returns false if it is absent. Otherwise it is erased from the map, removed from its group and dropped. Panics if its group is unset.
    pub fn remove_instance(&self, id: u32) -> bool {
        let Some(mut inst) = self.instances.borrow_mut().remove(&id) else { return false };
        let g = inst
            .group
            .clone()
            .expect("cInstance with a null group: the original crashes in cGroup_SC4RH::RemoveInstance");
        g.borrow_mut().remove_instance(&mut inst);
        true
    }

    /// Updates an instance by removing it and then inserting it with the new position and radius.
    pub fn update_instance(&self, id: u32, p: &Vector3, radius: f32) -> bool {
        self.remove_instance(id);
        self.insert_instance(id, p, radius)
    }

    /// Intersects two layers: `a_outer` true makes a the outer layer and b the inner one, false the reverse. This layer is cleared without keeping groups, and every inner group's match mark is reset. For each outer group, front to back, each unmarked inner group within reach is copied (centre and radius) to the front of this layer, counted in the group list length only, and marked. The walk stops once as many groups are matched as the inner group count.
    /// Copies are linked after the walk rather than as each one is made. The result is the same unless this layer is also `a` or `b`, which the scape manager never does.
    pub fn intersect(&self, a: &GroupLayer, b: &GroupLayer, a_outer: bool) {
        let (outer, inner) = if a_outer { (a, b) } else { (b, a) };
        self.clear(false);
        for g in inner.groups.borrow().iter() {
            g.borrow_mut().matched = 0;
        }
        let mut left = inner.group_count.get();
        if left == 0 {
            return;
        }
        let mut made: Vec<GroupRef> = Vec::new();
        'outer: for g13 in outer.groups.borrow().iter() {
            let g13 = g13.borrow().clone();
            let inner_groups = inner.groups.borrow();
            let mut it = inner_groups.iter();
            loop {
                let Some(g16) = it.next() else { continue 'outer };
                let mut g16 = g16.borrow_mut();
                if g16.matched == 0 {
                    let dy = g16.center.y - g13.center.y;
                    let dz = g16.center.z - g13.center.z;
                    let dx = g16.center.x - g13.center.x;
                    let dy_sq = dy * dy;
                    let dz_sq = dz * dz;
                    let dx_sq = dx * dx;
                    let planar_sq = dy_sq + dx_sq;
                    let dist_sq = dz_sq + planar_sq;
                    if g16.radius + g13.radius > dist_sq.sqrt() {
                        made.push(Rc::new(RefCell::new(GroupRH::new_at(g16.center, g16.radius))));
                        g16.matched = 1;
                        left = left.wrapping_sub(1);
                    }
                }
                if left == 0 {
                    break 'outer;
                }
            }
        }
        let mut groups = self.groups.borrow_mut();
        for g in made {
            groups.push_front(g);
        }
    }

    /// Collects group centres into `out`, pushing each to the front. When `clip` is set, only centres inside the rect are taken (x within [x1, x2], z within [y1, y2]). `count` counts the centres taken and `total` sums their peaks.
    pub fn get_positions(
        &self,
        rect: &GridRect<f32>,
        out: &mut Vec<Vector3>,
        count: &mut i32,
        total: &mut i32,
        clip: bool,
    ) {
        *count = 0;
        *total = 0;
        for g in self.groups.borrow().iter() {
            let g = g.borrow();
            let c = g.center;
            if clip && !(c.x >= rect.x1 && c.z >= rect.y1 && rect.x2 >= c.x && rect.y2 >= c.z) {
                continue;
            }
            out.insert(0, c);
            *count = count.wrapping_add(1);
            *total = total.wrapping_add(g.max_count.cast_signed());
        }
    }
}

impl Object for GroupLayer {
    // The interface lookup supports only IID 1. `AddRef` and `Release` use the default reference counting, with the memory freed by the `Rc`.
    framework::interfaces! { GroupLayer {
        dyn Object,
    } }
}
