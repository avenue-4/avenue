use super::tests_read::{bytes_of, sample};
use super::*;

/// The point-of-interest block of the sample city: count, type, point count and three floats.
const POI_TAIL: usize = 24;

fn without_deals() -> Vec<u8> {
    let c = sample(1);
    c.deals.borrow_mut().clear();
    c.local_deals.borrow_mut().clear();
    bytes_of(&c)
}

fn read(bytes: Vec<u8>) -> (bool, Rc<RegionalCity>) {
    let c = RegionalCity::new();
    let ok = c.read_stream(&BytesIStream::new(bytes));
    (ok, c)
}

/// Behaviour: a negative or huge deal count in either list fails the read after a bounded number of records.
#[test]
fn corrupt_deal_counts_return_quickly() {
    let bytes = without_deals();
    // The two deal counts sit just before the point-of-interest block.
    for at in [bytes.len() - POI_TAIL - 8, bytes.len() - POI_TAIL - 4] {
        assert_eq!(bytes[at..at + 4], [0; 4]);
        for count in [u32::MAX, 0x8000_0000, 0x7fff_ffff] {
            let mut b = bytes.clone();
            b[at..at + 4].copy_from_slice(&count.to_le_bytes());
            let (ok, c) = read(b);
            assert!(!ok, "count {count:#x} at {at}");
            assert!(c.deals.borrow().len() <= 2, "count {count:#x}: {} deals", c.deals.borrow().len());
        }
    }
}

/// Behaviour: a huge point-of-interest count fails the read at the end of the stream.
#[test]
fn corrupt_point_of_interest_counts_return_quickly() {
    let bytes = without_deals();
    let tail = bytes.len() - POI_TAIL;
    for at in [tail, tail + 8] {
        let mut b = bytes.clone();
        b[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(!read(b).0);
    }
}

/// Behaviour: the two written deal lists load into one list (they are split again when the city runs), so repeated
/// write and read cycles keep the number of deals, their kinds and their amounts.
#[test]
fn deals_survive_two_save_cycles() {
    let source = sample(1);
    let deal = |amount: i32| {
        let d = ::av_sim::neighbors_simulator::NeighborDeal::new();
        d.amount.set(amount);
        d as Rc<dyn NeighborDealInterface>
    };
    *source.deals.borrow_mut() = vec![deal(300)];
    *source.local_deals.borrow_mut() = vec![deal(41)];
    let totals = |c: &RegionalCity| {
        let all: Vec<_> = c.deals.borrow().iter().chain(c.local_deals.borrow().iter()).cloned().collect();
        (
            all.len(),
            all.iter().map(|d| d.get_amount()).sum::<i32>(),
            all.iter().map(|d| d.get_type()).collect::<Vec<_>>(),
        )
    };
    let expected = totals(&source);
    assert_eq!((expected.0, expected.1), (2, 341));
    let (ok, first) = read(bytes_of(&source));
    assert!(ok);
    assert_eq!(totals(&first), expected);
    let (ok, second) = read(bytes_of(&first));
    assert!(ok);
    assert_eq!(totals(&second), expected);
    assert_eq!(bytes_of(&second), bytes_of(&first));
}
