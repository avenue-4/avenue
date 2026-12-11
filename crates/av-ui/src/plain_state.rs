//! Accessor generation for plain-data state structs kept in a `RefCell`.
//!
//! Several UI types keep their scalar members in one `Send + Sync` state struct stored in a
//! `st: RefCell<State>` field. The macro below generates a getter and a `put_` setter per member.
//! Each accessor takes its own short borrow, so call sites cannot hold a borrow across calls.

/// Generates `fn field(&self) -> T` and `fn put_field(&self, v: T)` on `$owner` for each listed
/// member of the state struct stored in `$owner.$st`.
macro_rules! plain_state_accessors {
    ($owner:ty, $st:ident, { $($(#[$meta:meta])* $field:ident / $put:ident : $t:ty),* $(,)? }) => {
        impl $owner {
            $(
                $(#[$meta])*
                #[inline]
                #[allow(dead_code)]
                pub fn $field(&self) -> $t {
                    self.$st.borrow().$field
                }
                /// Stores the member; the value is evaluated before the borrow starts.
                #[inline]
                #[allow(dead_code)]
                pub fn $put(&self, v: $t) {
                    self.$st.borrow_mut().$field = v;
                }
            )*
        }
    };
}
pub(crate) use plain_state_accessors;
