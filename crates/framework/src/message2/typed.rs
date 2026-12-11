//! The typed face of the message server 2 (docs/ARCHITECTURE-TARGET.md section 3): sending and posting a typed message, subscribing to one, the per-class subscription lists ([`Subscriptions`], [`subscriptions!`](crate::subscriptions)) and the typed dispatch ([`match_msg!`](crate::match_msg)).
//! Plumbing only: each function here performs one fixed sequence of server calls, written once. A typed send creates a standard message, sets its type to `M::ID`, sets its data fields, and calls `MessageSend` on it; every sender follows this shape. A subscription list is the `AddNotification` calls a class makes in its Init, in order. It sits alongside the raw-ID path (`message_send`, `add_notification` with a number), which keeps working until the codemods of step S2 move the call sites over.

use super::{Message2, MessageId, MessageRef, MessageServer2Interface, TargetRef, make};

/// The typed calls of a MessageServer2Interface, for any server (the game's MessageServer2, the
/// test facade's recorder): `ctx().ms2().send(&CityPostInit { .. })`.
pub trait MessageServer2Ext {
    /// Sends a new standard message of type `M::ID` with `m` in its slots, and returns the server's
    /// answer.
    fn send<M: MessageId<Data = M>>(&self, m: &M) -> bool;
    /// Posts the same message, queued at the back (`to_front == false`) or at the
    /// front, delivered by the server's `OnTick`.
    fn post<M: MessageId<Data = M>>(&self, m: &M, to_front: bool) -> bool;
    /// Adds a notification of `target` for `M::ID`.
    fn subscribe<M: MessageId>(&self, target: &TargetRef) -> bool;
    /// Removes the notification of `target` for `M::ID`.
    fn unsubscribe<M: MessageId>(&self, target: &TargetRef) -> bool;
}

impl<S: MessageServer2Interface + ?Sized> MessageServer2Ext for S {
    fn send<M: MessageId<Data = M>>(&self, m: &M) -> bool {
        self.message_send(&make::<M>(m))
    }
    fn post<M: MessageId<Data = M>>(&self, m: &M, to_front: bool) -> bool {
        self.message_post(&make::<M>(m), to_front)
    }
    fn subscribe<M: MessageId>(&self, target: &TargetRef) -> bool {
        self.add_notification(target, M::ID)
    }
    fn unsubscribe<M: MessageId>(&self, target: &TargetRef) -> bool {
        self.remove_notification(target, M::ID)
    }
}

/// The message types a class subscribes to, in the order its Init calls `AddNotification` (and its Shutdown `RemoveNotification`, when the order is the same; a class whose Shutdown removes in another order declares a second list). Declared with [`subscriptions!`](crate::subscriptions) from the catalog's names:
/// ```ignore
/// Subscribes in the aura simulator's Init, in this order:
/// const SUBSCRIPTIONS: Subscriptions = subscriptions![OccupantInserted, OccupantRemoved];
/// Self::SUBSCRIPTIONS.add(&*ctx().ms2(), &self.target());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscriptions {
    ids: &'static [u32],
}

impl Subscriptions {
    pub const fn new(ids: &'static [u32]) -> Subscriptions {
        Subscriptions { ids }
    }
    /// The message types, in call order.
    pub const fn ids(&self) -> &'static [u32] {
        self.ids
    }
    pub fn contains(&self, id: u32) -> bool {
        self.ids.contains(&id)
    }
    /// AddNotification(target, id) for each type in order. Every call is made; the answer is true
    /// when every call answered true (the original's loops ignore the answers).
    pub fn add<S: MessageServer2Interface + ?Sized>(&self, server: &S, target: &TargetRef) -> bool {
        let mut all = true;
        for &id in self.ids {
            all &= server.add_notification(target, id);
        }
        all
    }
    /// RemoveNotification(target, id) for each type in order; the answer as [`Self::add`].
    pub fn remove<S: MessageServer2Interface + ?Sized>(&self, server: &S, target: &TargetRef) -> bool {
        let mut all = true;
        for &id in self.ids {
            all &= server.remove_notification(target, id);
        }
        all
    }
}

/// `subscriptions![A, B, ..]`: the [`Subscriptions`] of the catalog types `A`, `B`.. in that order.
/// Usable in a `const`.
#[macro_export]
macro_rules! subscriptions {
    ($($m:ty),* $(,)?) => {
        $crate::message2::Subscriptions::new(&[$(<$m as $crate::message2::MessageId>::ID),*])
    };
}

/// The message a [`match_msg!`](crate::match_msg) reads, from what `DoMessage` has in hand
/// (`&MessageRef`, `&dyn Message2`, a concrete message).
pub trait AsMessage2 {
    fn as_message2(&self) -> &dyn Message2;
}

impl AsMessage2 for MessageRef {
    fn as_message2(&self) -> &dyn Message2 {
        &**self
    }
}

impl<T: Message2> AsMessage2 for T {
    fn as_message2(&self) -> &dyn Message2 {
        self
    }
}

impl AsMessage2 for dyn Message2 {
    fn as_message2(&self) -> &dyn Message2 {
        self
    }
}

/// The typed dispatch of a `DoMessage`:
///
/// ```ignore
/// match_msg!(msg {
///     ExemplarChanged(m) if (m.group, m.instance) == TUNABLES => self.read_tunables(),
///     OccupantInserted(m) => self.on_occupant(m.occupant, true),
///     OccupantRemoved(_) | OccupantMoved(_) => { self.dirty() }
///     CityPostInit(_) => self.rebuild(),
///     _ => {}
/// })
/// ```
///
/// It is `match msg.get_type() { <A as MessageId>::ID => { let m = A::take(msg); .. } .. }` and
/// nothing else: the same compares, in the order written. Arms:
/// - `A(p) => body`: the type's data bound to the pattern `p`;
/// - `A(p) if guard => body`: the guard sees `p` too (the data is taken once for the guard and
///   once for the body; `take` only reads slots); a false guard goes on to the next arms, as the
///   original's `if (type == A && cond)` followed by more tests does;
/// - `A(_) | B(_) [if guard] => body`: one arm for several types (no data binding; the body reads
///   `msg` itself).
///
/// An arm's type may be a path (`msg::CityPostInit(_)`). A block body needs no comma; an
/// expression body does. The last arm is `_ => ..`. The message is `msg` (an identifier) or
/// `(expr)`.
#[macro_export]
macro_rules! match_msg {
    (($msg:expr) { $($arms:tt)* }) => {
        $crate::match_msg!(@go __msg ($msg) [] $($arms)*)
    };
    ($msg:ident { $($arms:tt)* }) => {
        $crate::match_msg!(@go __msg ($msg) [] $($arms)*)
    };
    (@go $mv:ident ($msg:expr) [$($acc:tt)*] _ => $default:expr $(,)?) => {{
        #[allow(unused_imports, reason = "some expansions resolve the method without this trait import")]
        use $crate::message2::AsMessage2 as _;
        let $mv: &dyn $crate::message2::Message2 = ($msg).as_message2();
        match $crate::message2::Message2::get_type($mv) {
            $($acc)*
            _ => $default,
        }
    }};
    // `A(_) | B(_) [if guard] =>`: one arm, one ID per type
    (@go $mv:ident ($msg:expr) [$($acc:tt)*]
        $($seg:ident)::+ (_) $(| $($seg2:ident)::+ (_))+ $(if $g:expr)? => $($rest:tt)*) => {
        $crate::match_msg!(@body $mv ($msg) [$($acc)*]
            [<$($seg)::+ as $crate::message2::MessageId>::ID
                $(| <$($seg2)::+ as $crate::message2::MessageId>::ID)+ $(if $g)?]
            [] $($rest)*)
    };
    // `A(p) if guard =>`
    (@go $mv:ident ($msg:expr) [$($acc:tt)*] $($seg:ident)::+ ($p:pat) if $g:expr => $($rest:tt)*) => {
        $crate::match_msg!(@body $mv ($msg) [$($acc)*]
            [<$($seg)::+ as $crate::message2::MessageId>::ID
                if { let $p = $crate::match_msg!(@take $mv $($seg)::+); $g }]
            // the guard may be the binding's only reader (`A(m) if m.x == 0 => "..."`), and it
            // cannot be named `_m` there: the body's copy of the binding may go unused
            [#[allow(unused_variables)] let $p = $crate::match_msg!(@take $mv $($seg)::+);] $($rest)*)
    };
    // `A(p) =>`
    (@go $mv:ident ($msg:expr) [$($acc:tt)*] $($seg:ident)::+ ($p:pat) => $($rest:tt)*) => {
        $crate::match_msg!(@body $mv ($msg) [$($acc)*]
            [<$($seg)::+ as $crate::message2::MessageId>::ID]
            [let $p = $crate::match_msg!(@take $mv $($seg)::+);] $($rest)*)
    };
    (@body $mv:ident ($msg:expr) [$($acc:tt)*] [$($head:tt)*] [$($bind:tt)*] $body:block $(,)? $($rest:tt)*) => {
        $crate::match_msg!(@go $mv ($msg) [$($acc)* $($head)* => { $($bind)* $body }] $($rest)*)
    };
    (@body $mv:ident ($msg:expr) [$($acc:tt)*] [$($head:tt)*] [$($bind:tt)*] $body:expr, $($rest:tt)*) => {
        $crate::match_msg!(@go $mv ($msg) [$($acc)* $($head)* => { $($bind)* $body }] $($rest)*)
    };
    (@take $mv:ident $($seg:ident)::+) => {
        <$($seg)::+ as $crate::message2::MessageId>::take($mv)
            .unwrap_or_else(|| unreachable!("a message! type's take answers Some"))
    };
}

#[cfg(test)]
mod tests;
