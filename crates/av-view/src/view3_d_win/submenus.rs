//! Submenu support for building menus: how the community submenu exemplar properties are read and how a menu's
//! buildings are split between the menu itself and its submenus.
//!
//! Three exemplar properties describe a submenu:
//! - `Building Submenus` ([`PROP_BUILDING_SUBMENUS`]) on a building: the submenu groups the building belongs to.
//! - `Submenu Parent ID` ([`PROP_SUBMENU_PARENT_ID`]) on a submenu button: the menu the button sits in.
//! - `Submenu Button ID` ([`PROP_SUBMENU_BUTTON_ID`]) on a submenu button: the submenu group the button opens.
//!
//! Everything here is plain data in and out, so a menu built without any submenu exemplar is exactly the menu the
//! game builds without this module: [`MenuLayout::items`] then holds every building of the menu, in order.

/// Exemplar property: the submenu groups a building belongs to (array of `u32`).
pub const PROP_BUILDING_SUBMENUS: u32 = 0xaa1d_d399;
/// Exemplar property of a submenu button: the id of the menu the button is shown in.
pub const PROP_SUBMENU_PARENT_ID: u32 = 0x8a26_02ca;
/// Exemplar property of a submenu button: the id of the submenu group the button opens.
pub const PROP_SUBMENU_BUTTON_ID: u32 = 0x8a26_02cc;

/// A submenu button: shown in `parent_menu`, opens the group `button_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmenuButton {
    /// The menu the button sits in.
    pub parent_menu: u32,
    /// The submenu group the button opens.
    pub button_id: u32,
}

/// A building as the menu sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuBuilding<B> {
    /// The building (its key, or whatever the caller identifies it by).
    pub building: B,
    /// The menus it belongs to (its menu ids).
    pub menus: Vec<u32>,
    /// The submenu groups it belongs to; empty for a building without the property.
    pub submenus: Vec<u32>,
}

/// What a menu shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuLayout<B> {
    /// The submenu buttons of the menu, in the order they were declared, each group once.
    pub buttons: Vec<u32>,
    /// The buildings listed directly in the menu, in their original order.
    pub items: Vec<B>,
}

/// The submenu button a pair of property values describes. Both values are needed: a button without a parent menu
/// or without a group to open is ignored.
#[must_use]
pub fn parse_button(parent: Option<u32>, button: Option<u32>) -> Option<SubmenuButton> {
    Some(SubmenuButton { parent_menu: parent?, button_id: button? })
}

/// The submenu groups of a `Building Submenus` value: each group once, in order.
#[must_use]
pub fn parse_building_submenus(values: &[u32]) -> Vec<u32> {
    let mut groups = Vec::with_capacity(values.len());
    for &v in values {
        if !groups.contains(&v) {
            groups.push(v);
        }
    }
    groups
}

/// The layout of `menu`: its submenu buttons, and the buildings of the menu that no button of it takes over.
/// A building that belongs to one of the menu's submenu groups moves into that submenu and leaves the menu.
#[must_use]
pub fn layout_menu<B: Clone>(menu: u32, buttons: &[SubmenuButton], buildings: &[MenuBuilding<B>]) -> MenuLayout<B> {
    let mut own: Vec<u32> = Vec::new();
    for b in buttons.iter().filter(|b| b.parent_menu == menu) {
        if !own.contains(&b.button_id) {
            own.push(b.button_id);
        }
    }
    let items = buildings
        .iter()
        .filter(|b| b.menus.contains(&menu) && !b.submenus.iter().any(|g| own.contains(g)))
        .map(|b| b.building.clone())
        .collect();
    MenuLayout { buttons: own, items }
}

/// The buildings the submenu `group` opens, in their original order.
#[must_use]
pub fn submenu_items<B: Clone>(group: u32, buildings: &[MenuBuilding<B>]) -> Vec<B> {
    buildings.iter().filter(|b| b.submenus.contains(&group)).map(|b| b.building.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn building(name: &'static str, menus: &[u32], submenus: &[u32]) -> MenuBuilding<&'static str> {
        MenuBuilding { building: name, menus: menus.to_vec(), submenus: submenus.to_vec() }
    }

    /// Behaviour: the property ids are the community submenu ones.
    /// Why: port-only; exemplars written for the Submenus DLL carry exactly these ids.
    #[test]
    fn property_ids() {
        assert_eq!(PROP_BUILDING_SUBMENUS, 0xaa1d_d399);
        assert_eq!(PROP_SUBMENU_PARENT_ID, 0x8a26_02ca);
        assert_eq!(PROP_SUBMENU_BUTTON_ID, 0x8a26_02cc);
    }

    /// Behaviour: a button needs both its parent menu and its group; one value alone is not a button.
    /// Why: port-only; an exemplar with a half-written button must not produce a button that opens nothing.
    #[test]
    fn a_button_needs_both_values() {
        assert_eq!(parse_button(Some(5), Some(9)), Some(SubmenuButton { parent_menu: 5, button_id: 9 }));
        assert_eq!(parse_button(Some(5), None), None);
        assert_eq!(parse_button(None, Some(9)), None);
        assert_eq!(parse_button(None, None), None);
    }

    /// Behaviour: a building's submenu groups keep their order and drop repeats.
    /// Why: port-only; a repeated group would list the building twice in its submenu.
    #[test]
    fn building_submenus_drop_repeats() {
        assert_eq!(parse_building_submenus(&[3, 1, 3, 2, 1]), [3, 1, 2]);
        assert!(parse_building_submenus(&[]).is_empty());
    }

    /// Behaviour: with no submenu button, a menu lists every building of it, in order, and no button.
    /// Why: port-only; a game without submenu exemplars must see the menus it always had.
    #[test]
    fn without_submenus_the_menu_is_unchanged() {
        let all = [building("a", &[5], &[]), building("b", &[6], &[]), building("c", &[5, 6], &[])];
        let layout = layout_menu(5, &[], &all);
        assert!(layout.buttons.is_empty());
        assert_eq!(layout.items, ["a", "c"]);
        assert_eq!(layout_menu(6, &[], &all).items, ["b", "c"]);
    }

    /// Behaviour: the buildings of a submenu group leave the parent menu and show under the group; the other
    /// buildings of the menu stay.
    /// Why: port-only; this is the grouping a submenu button exists for.
    #[test]
    fn a_parent_menu_hands_its_group_to_the_button() {
        let all = [
            building("a", &[5], &[]),
            building("b", &[5], &[9]),
            building("c", &[5], &[9, 4]),
            building("d", &[6], &[9]),
        ];
        let buttons = [SubmenuButton { parent_menu: 5, button_id: 9 }];
        let layout = layout_menu(5, &buttons, &all);
        assert_eq!(layout.buttons, [9]);
        assert_eq!(layout.items, ["a"]);
        assert_eq!(submenu_items(9, &all), ["b", "c", "d"]);
        assert!(submenu_items(7, &all).is_empty());
    }

    /// Behaviour: a button only takes buildings out of its own parent menu, and a group declared twice is one button.
    /// Why: port-only; a button of another menu must not empty this one.
    #[test]
    fn a_button_of_another_menu_changes_nothing() {
        let all = [building("a", &[5], &[9]), building("b", &[6], &[9])];
        let buttons = [
            SubmenuButton { parent_menu: 6, button_id: 9 },
            SubmenuButton { parent_menu: 5, button_id: 8 },
            SubmenuButton { parent_menu: 5, button_id: 8 },
        ];
        let five = layout_menu(5, &buttons, &all);
        assert_eq!(five.buttons, [8]);
        assert_eq!(five.items, ["a"], "group 9 is not a submenu of menu 5");
        let six = layout_menu(6, &buttons, &all);
        assert_eq!(six.buttons, [9]);
        assert!(six.items.is_empty());
    }
}
