use super::*;
use crate::mac::snd::Snd;

/// The map is an unordered map keyed by unsigned id, holding ref-counted sound handles. The hash is the identity and the max load factor is 1.
/// Unregistering a sound erases the first entry holding it in node order. Shutdown releases sounds in that same order.
/// Inserting 1, 2, 3, 8 into the empty map: 1 gets 2 buckets; 2 goes to the empty bucket 0, at the list head; 3 grows the table to 5 buckets (`max(2*2 + 1, 3)`, prime) and goes to the empty bucket 3, at the head; 8 lands in bucket 3 (8 % 5), before its first node. The list is 8, 3, 2, 1.
#[test]
fn registered_sounds_keep_the_libcxx_node_order() {
    let mgr = SndMgrImpl::new();
    let snd: Rc<dyn SndInterface> = Snd::new();
    for id in [1, 2, 3, 8] {
        mgr.register_snd(snd.clone(), id);
    }
    assert_eq!(mgr.registered_snd_ids(), vec![8, 3, 2, 1]);
    // The same sound under four ids: each UnregisterSnd(snd) drops the first one in node order.
    mgr.unregister_snd(&snd);
    assert_eq!(mgr.registered_snd_ids(), vec![3, 2, 1]);
    mgr.unregister_snd(&snd);
    assert_eq!(mgr.registered_snd_ids(), vec![2, 1]);
    mgr.unregister_snd(&snd);
    assert_eq!(mgr.registered_snd_ids(), vec![1]);
}
