use super::*;
use std::cell::RefCell;

struct Owner {
    freed: RefCell<Vec<usize>>,
}
impl TextureBindingOwner for Owner {
    fn free_binding_key(&self, key: usize) {
        self.freed.borrow_mut().push(key);
    }
}

#[test]
fn standalone_binding_counts_and_textures() {
    let b = TextureBindingRef::standalone(vec![7, 8]);
    assert_eq!(b.texture(0), 7);
    assert_eq!(b.textures(), &[7, 8]);
    assert_eq!(b.ref_count(), 1);
    let c = b.add_ref();
    assert_eq!(b.ref_count(), 2);
    assert_eq!(b, c);
    assert_eq!(b.key(), c.key());
    assert_ne!(b, TextureBindingRef::standalone(vec![7, 8]));
    drop(c);
    assert_eq!(b.ref_count(), 1);
}

/// Release: `FreeBinding` only runs when the count drops back to the factory's own reference.
#[test]
fn release_to_one_frees_on_the_owner() {
    let owner = Rc::new(Owner { freed: RefCell::new(Vec::new()) });
    let weak: Weak<dyn TextureBindingOwner> = Rc::downgrade(&owner) as Weak<dyn TextureBindingOwner>;
    let obj = Rc::new(BindingObj::new(vec![3], Some(weak)));
    let key = Rc::as_ptr(&obj) as usize;
    let h1 = TextureBindingRef::from_obj(obj.clone());
    let h2 = h1.add_ref();
    assert_eq!(h1.ref_count(), 3);
    drop(h2);
    assert!(owner.freed.borrow().is_empty());
    drop(h1);
    assert_eq!(*owner.freed.borrow(), vec![key]);
    // A dead owner is skipped.
    drop(owner);
    let h3 = TextureBindingRef::from_obj(obj.clone());
    drop(h3);
    assert_eq!(Rc::strong_count(&obj), 1);
}

#[test]
fn buffer_info_fields() {
    let data = [1u8, 2, 3, 4];
    let info = TextureBufferInfo {
        frames: 1,
        levels: 2,
        width: 2,
        height: 1,
        format: 5,
        data_type: 6,
        level_data: vec![&data[..], &data[2..]],
    };
    let c = info.clone();
    assert_eq!(c.level_data.len(), (c.frames * c.levels) as usize);
    assert_eq!(c.level_data[1], &[3, 4]);
    assert_eq!((c.width, c.height, c.format, c.data_type), (2, 1, 5, 6));
}

/// Texture lists of every shape: none, one, several, and ids at the ends of the range.
fn sample_lists() -> Vec<Vec<u32>> {
    vec![vec![], vec![7], vec![7, 8], vec![0, 1, 2], vec![u32::MAX, 0], (0..40).map(|i| i * 3 + 1).collect()]
}

/// The first id kept beside the list is always the list's own first id, and the list reads back
/// unchanged.
#[test]
fn first_id_is_the_lists_first_id() {
    for list in sample_lists() {
        let ids = TextureIds::from(list.clone());
        assert_eq!(ids.first(), list.first().copied(), "{list:?}");
        assert_eq!(&ids[..], &list[..]);
        assert_eq!(ids.len(), list.len());
        assert_eq!(ids.as_slice(), &list[..]);
    }
}

/// `texture(frame)` returns the list's id for every frame, through the kept first id for frame 0.
#[test]
fn texture_reads_every_frame_from_the_list() {
    for list in sample_lists() {
        let b = TextureBindingRef::standalone(list.clone());
        assert_eq!(b.textures(), &list[..]);
        for (frame, &id) in list.iter().enumerate() {
            assert_eq!(b.texture(frame), id, "{list:?} frame {frame}");
        }
    }
}

/// An empty binding has no first texture: reading it panics, as it always did.
#[test]
#[should_panic(expected = "index out of bounds")]
fn texture_of_an_empty_binding_panics() {
    let _ = TextureBindingRef::standalone(Vec::new()).texture(0);
}

/// A frame past the list panics, as it always did, even when the list has a first id.
#[test]
#[should_panic(expected = "index out of bounds")]
fn texture_past_the_list_panics() {
    let _ = TextureBindingRef::standalone(vec![5]).texture(1);
}

/// The list can only change by replacing it whole, and every replacement (adding, changing,
/// removing, clearing ids) brings its own first id.
#[test]
fn replacing_the_list_replaces_the_first_id() {
    let mut obj = BindingObj::new(vec![1, 2, 3], None);
    type Edit = fn(&mut Vec<u32>);
    let edits: [(&str, Edit); 6] = [
        ("add to the front", |v| v.insert(0, 50)),
        ("add to the back", |v| v.push(60)),
        ("change the first", |v| v[0] = 70),
        ("remove the first", |v| {
            v.remove(0);
        }),
        ("clear", Vec::clear),
        ("refill", |v| *v = vec![90, 91]),
    ];
    for (name, edit) in edits {
        let mut list = obj.textures.to_vec();
        edit(&mut list);
        obj.textures = TextureIds::from(list.clone());
        assert_eq!(obj.textures.first(), list.first().copied(), "{name}");
        assert_eq!(&obj.textures[..], &list[..], "{name}");
    }
    // Through a shared binding: the only writer is `Rc::get_mut`, with a single handle.
    let mut rc = Rc::new(BindingObj::new(vec![4, 5], None));
    Rc::get_mut(&mut rc).unwrap().textures = TextureIds::from(vec![6]);
    let b = TextureBindingRef::from_obj(rc);
    assert_eq!((b.texture(0), b.textures()), (6, &[6][..]));
}

/// The debug output still shows the plain list.
#[test]
fn debug_shows_the_plain_list() {
    assert_eq!(format!("{:?}", BindingObj::new(vec![7, 8], None)), "BindingObj { textures: [7, 8], factory: false }");
}
