use super::*;
use av_iface::*;

/// An exemplar that is only ever compared by identity.
struct Ex;
impl Object for Ex {}
impl FakeResExemplarInterface for Ex {}

/// Makes the registered exemplar the holder's default. Setting the same exemplar again changes nothing, and an unknown address or 0 results in null.
#[test]
fn set_default_exemplar_raw_sets_the_holder_default() {
    use av_iface::ExemplarPropertyHolderInterface as _;
    let rp = crate::automata_leaves::SC4RiotPoliceCom::new();
    let ex: Rc<dyn av_iface::ResExemplarInterface> = Rc::new(Ex);
    let raw = crate::automata::register_exemplar_object(&ex);
    let holder = || rp.automaton().occ.holder().get_default_exemplar();
    assert!(holder().is_none());
    set_default_exemplar_raw(&*rp, raw);
    assert!(holder().is_some_and(|h| std::ptr::addr_eq(Rc::as_ptr(&h), Rc::as_ptr(&ex))));
    set_default_exemplar_raw(&*rp, raw);
    assert!(holder().is_some_and(|h| std::ptr::addr_eq(Rc::as_ptr(&h), Rc::as_ptr(&ex))));
    set_default_exemplar_raw(&*rp, 0);
    assert!(holder().is_none());
    crate::automata::release_exemplar_object(raw);
    set_default_exemplar_raw(&*rp, raw);
    assert!(holder().is_none());
}
