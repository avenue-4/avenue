use super::*;

#[test]
fn test_push_pop() {
    let mut list: UnknownList<u32> = UnknownList::new();
    assert!(list.is_empty());

    list.push_back(1);
    list.push_back(2);
    list.push_back(3);
    assert_eq!(list.size(), 3);

    assert_eq!(list.pop_front(), Some(1));
    assert_eq!(list.pop_back(), Some(3));
    assert_eq!(list.size(), 1);
    assert_eq!(list.get_element(0), Some(&2));
}

#[test]
fn test_push_front_back() {
    let mut list: UnknownList<i32> = UnknownList::new();
    list.push_front(2);
    list.push_front(1);
    list.push_back(3);

    assert_eq!(list.get_element(0), Some(&1));
    assert_eq!(list.get_element(1), Some(&2));
    assert_eq!(list.get_element(2), Some(&3));
}

#[test]
fn test_peek() {
    let mut list: UnknownList<&str> = UnknownList::new();
    assert_eq!(list.peek_front(), None);
    assert_eq!(list.peek_back(), None);

    list.push_back("first");
    list.push_back("last");
    assert_eq!(list.peek_front(), Some(&"first"));
    assert_eq!(list.peek_back(), Some(&"last"));
}

#[test]
fn test_clear() {
    let mut list: UnknownList<u32> = UnknownList::new();
    list.push_back(1);
    list.push_back(2);
    list.clear();
    assert!(list.is_empty());
    assert_eq!(list.size(), 0);
}

#[test]
fn test_clone_list() {
    let mut list: UnknownList<u32> = UnknownList::new();
    list.push_back(10);
    list.push_back(20);
    list.push_back(30);

    let cloned = list.create_clone();
    assert_eq!(cloned.size(), 3);
    assert_eq!(cloned.get_element(0), Some(&10));
    assert_eq!(cloned.get_element(2), Some(&30));
}

#[test]
fn test_copy_from() {
    let mut src: UnknownList<u32> = UnknownList::new();
    src.push_back(1);
    src.push_back(2);

    let mut dst: UnknownList<u32> = UnknownList::new();
    dst.push_back(99);
    dst.copy_from(&src);
    assert_eq!(dst.size(), 2);
    assert_eq!(dst.get_element(0), Some(&1));
}

#[test]
fn test_push_front_list() {
    let mut main: UnknownList<u32> = UnknownList::new();
    main.push_back(3);
    main.push_back(4);

    let mut prefix: UnknownList<u32> = UnknownList::new();
    prefix.push_back(1);
    prefix.push_back(2);

    main.push_front_list(&prefix);
    assert_eq!(main.size(), 4);
    assert_eq!(main.get_element(0), Some(&1));
    assert_eq!(main.get_element(1), Some(&2));
    assert_eq!(main.get_element(2), Some(&3));
    assert_eq!(main.get_element(3), Some(&4));
}

#[test]
fn test_push_back_list() {
    let mut main: UnknownList<u32> = UnknownList::new();
    main.push_back(1);

    let mut suffix: UnknownList<u32> = UnknownList::new();
    suffix.push_back(2);
    suffix.push_back(3);

    main.push_back_list(&suffix);
    assert_eq!(main.size(), 3);
}

#[test]
fn test_enumerate() {
    let mut list: UnknownList<u32> = UnknownList::new();
    list.push_back(1);
    list.push_back(2);
    list.push_back(3);

    let mut sum = 0u32;
    list.enumerate(|&v| {
        sum += v;
        true
    });
    assert_eq!(sum, 6);
}

#[test]
fn test_enumerate_early_stop() {
    let mut list: UnknownList<u32> = UnknownList::new();
    list.push_back(1);
    list.push_back(2);
    list.push_back(3);

    let mut count = 0;
    let result = list.enumerate(|_| {
        count += 1;
        count < 2
    });
    assert!(!result);
    assert_eq!(count, 2);
}

#[test]
fn test_ref_count() {
    let list: UnknownList<u32> = UnknownList::new();
    assert_eq!(list.ref_count(), 1);
    assert_eq!(list.add_ref(), 2);
    assert_eq!(list.add_ref(), 3);
    assert_eq!(list.release(), 2);
}

#[test]
fn test_get_element_out_of_bounds() {
    let list: UnknownList<u32> = UnknownList::new();
    assert_eq!(list.get_element(0), None);
    assert_eq!(list.get_element(100), None);
}
