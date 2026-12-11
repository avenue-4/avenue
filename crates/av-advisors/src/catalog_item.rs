//! CatalogItem: port of the original game module (sheet R3-O0-02).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

pub struct CatalogItem {
    /// A string holding the item's name.
    pub name: RefCell<EngineString>,
    /// A string holding the item's description.
    pub description: RefCell<EngineString>,
    pub cost: Cell<i32>,
    /// The icon buffer for the item. The item owns it and releases it when the item is dropped.
    pub icon: RefCell<Option<Rc<dyn BufferInterface>>>,
    pub item_type: Cell<i32>,
    pub item_id: Cell<i32>,
    // Reference counting is left to the enclosing Rc; no separate count is kept here.
    pub enabled: Cell<bool>,
}

impl CatalogItem {
    /// Creates an item with empty strings, zero cost, type, id and icon, and enabled set to true.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            name: RefCell::new(EngineString::new()),
            description: RefCell::new(EngineString::new()),
            cost: Cell::new(0),
            icon: RefCell::new(None),
            item_type: Cell::new(0),
            item_id: Cell::new(0),
            enabled: Cell::new(true),
        })
    }
}

/// Clears the icon first, then the two strings are dropped; in Rust this is the Rc and string drops.
impl Drop for CatalogItem {
    fn drop(&mut self) {
        let icon = self.icon.borrow_mut().take();
        drop(icon);
    }
}

impl Object for CatalogItem {
    // Exposes the base interface and the catalog item interface.
    framework::interfaces! { CatalogItem {
        dyn Object,
        dyn CatalogItemInterface,
    } }
}

impl CatalogItemInterface for CatalogItem {
    /// Returns the item's name.
    fn get_name(&self) -> EngineString {
        EngineString::from_str(self.name.borrow().as_str())
    }
    /// Returns the item's description.
    fn get_description(&self) -> EngineString {
        EngineString::from_str(self.description.borrow().as_str())
    }
    /// Returns the item's cost.
    fn get_cost(&self) -> i32 {
        self.cost.get()
    }
    /// Returns the icon, if set, without taking an extra reference.
    fn get_icon(&self) -> Option<Rc<dyn BufferInterface>> {
        self.icon.borrow().clone()
    }
    /// Returns the item type.
    fn get_item_type(&self) -> i32 {
        self.item_type.get()
    }
    /// Returns the item ID.
    fn get_item_id(&self) -> i32 {
        self.item_id.get()
    }
    /// Returns whether the item is enabled.
    fn get_enabled(&self) -> bool {
        self.enabled.get()
    }
    /// Sets whether the item is enabled.
    fn set_enabled(&self, is_enabled: bool) {
        self.enabled.set(is_enabled);
    }
}
