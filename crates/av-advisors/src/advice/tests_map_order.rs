//! The order of an advisor's current-advice map among advices of the same priority.
use super::*;

/// Advices of one priority with the given guids and session ids, handed out from the highest
/// address down: their address order is the list reversed, which the callers pick to differ from
/// the session order.
fn advices_against_address_order(priority: i32, by_session: &[(u32, i32)]) -> Vec<Rc<Advice>> {
    let mut v: Vec<Rc<Advice>> = by_session.iter().map(|_| Advice::new()).collect();
    v.sort_by_key(|a| std::cmp::Reverse(Rc::as_ptr(a).cast::<()>() as usize));
    for (a, &(guid, session)) in v.iter().zip(by_session) {
        a.put_priority(priority);
        a.put_guid(guid.cast_signed());
        a.put_session_id(session);
    }
    v
}

fn guids_in_map_order(advices: &[Rc<Advice>]) -> Vec<u32> {
    let mut map = CurrentAdvices::new();
    for (i, a) in advices.iter().enumerate() {
        let advice: Rc<dyn AdviceInterface> = a.clone();
        map.insert(AdviceKey::new(advice), i32::try_from(i).unwrap());
    }
    map.keys().map(|k| k.0.get_guid().cast_unsigned()).collect()
}

/// Behaviour: advices of the same priority sit in the current-advice map in the order they were
/// created (their session ids), wherever they live in memory. Why: the original's map compares
/// the priority, then the advice pointers; in its reference runs every advice is allocated at a
/// higher address than the ones before, so the pointer order is the creation order. Two runs of
/// the original on Kensington list advisor 25's priority-45 advices as aa712dba (session 2405),
/// ca712973 (2462), 6a712aae (2636), and advisor 28's priority-10 advices as 8a89abce (2418),
/// 8a89ac07 (2538), aa8c9929 (2774); address order matched session order for all 2814 advices.
#[test]
fn equal_priority_advices_follow_creation_order() {
    let adv25 = advices_against_address_order(45, &[(0x6a71_2aae, 2636), (0xaa71_2dba, 2405), (0xca71_2973, 2462)]);
    assert_eq!(guids_in_map_order(&adv25), [0xaa71_2dba, 0xca71_2973, 0x6a71_2aae]);
    let adv28 = advices_against_address_order(10, &[(0xaa8c_9929, 2774), (0x8a89_ac07, 2538), (0x8a89_abce, 2418)]);
    assert_eq!(guids_in_map_order(&adv28), [0x8a89_abce, 0x8a89_ac07, 0xaa8c_9929]);
}

/// Behaviour: a newly created advice gets the next session id, so among advices of one priority
/// it lands after every advice created before it. Why: the original's constructor takes its
/// session id from a counter it increments, and its map order is creation order (see above).
#[test]
fn a_new_advice_lands_after_the_older_ones_of_its_priority() {
    let older: Vec<Rc<Advice>> = (0..8).map(|_| Advice::new()).collect();
    let newer = Advice::new();
    let mut all = older.clone();
    all.insert(0, newer.clone());
    for (i, a) in all.iter().enumerate() {
        a.put_priority(45);
        a.put_guid(i32::try_from(i).unwrap() + 1);
    }
    let order = guids_in_map_order(&all);
    assert_eq!(order.last(), Some(&1), "the newest advice must come last: {order:?}");
}
