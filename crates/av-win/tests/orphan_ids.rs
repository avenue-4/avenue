//! B0030/B0031: IDs the port had wrong (0x649b05be, 0x88716aa3) and that the original never names.

use av_win::html::{CMD_SCROLL, DIRECTOR_ID};

/// The director's ID must be `0x649b0fbe`. The earlier value, `0x649b05be`, meant the director never registered under the ID it is looked up by.
#[test]
fn www_director_id_is_the_one_the_original_returns() {
    assert_eq!(DIRECTOR_ID, 0x649b_0fbe);
}

/// The scrollbar command is `0x887113a3`. With the earlier value, `0x88716aa3`, the scrollbar never scrolled the page.
#[test]
fn html_scroll_command_is_the_one_gz_on_command_compares() {
    assert_eq!(CMD_SCROLL, 0x8871_13a3);
}
