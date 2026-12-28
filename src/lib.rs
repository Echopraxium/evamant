//! In-memory state shared between threads, where every change is kept whole or undone whole, and
//! where rules declared once can't be bypassed.
//!
//! ```
//! use evamant::{state, Broken, Map, Rule, Store, Value};
//!
//! #[derive(Clone)]
//! struct Account { balance: i64 }
//!
//! impl Rule for Account {
//!     fn check(&self) -> Result<(), &'static str> {
//!         if self.balance >= 0 { Ok(()) } else { Err("no debt") }
//!     }
//! }
//!
//! state! {
//!     struct Bank as BankTx {
//!         accounts: Map<&'static str, Account>,
//!         fees: Value<i64>,
//!     }
//! }
//! impl Rule for Bank {}
//!
//! let bank = Store::new(Bank {
//!     accounts: Map::from_iter([("ann", Account { balance: 100 }), ("bob", Account { balance: 0 })]),
//!     fees: Value::new(0),
//! })?;
//!
//! let transfer = |amount: i64| bank.atomic(|b| {
//!     b.accounts.get_mut("ann").unwrap().balance -= amount + 1;
//!     b.accounts.get_mut("bob").unwrap().balance += amount;
//!     *b.fees += 1;
//!     Ok::<_, Broken>(())
//! });
//!
//! assert!(transfer(60).is_ok());
//! assert_eq!(transfer(60).unwrap_err().rule(), "no debt"); // nothing has changed
//! bank.read(|b| {
//!     assert_eq!(b.accounts["ann"].balance, 39);
//!     assert_eq!(b.accounts["bob"].balance, 60);
//!     assert_eq!(*b.fees, 1);
//! });
//! # Ok::<(), Broken>(())
//! ```
//!
//! # When is a change undone?
//!
//! - The closure returns `Err`.
//! - A rule is broken once the closure has finished. In the middle, it may be.
//! - The closure panics.
//!
//! After a refusal, a fallback can take over at once: see [`Store::plan`].
//!
//! # What it costs
//!
//! Before a row changes, its old value is copied to a journal; only changed rows are checked. The
//! cost depends on what an operation changes, not on the size of the state.
//!
//! # Limits
//!
//! - One lock protects the whole state. Readers run together, but a long read delays writers.
//! - Only the state is undone. Send messages and write files in [`state!`]'s `on_commit`.
//! - Nothing is saved to disk.
//! - A row that changes through `&self` (`Cell`, `Mutex`, atomics) escapes the journal and the rules.
//! - `Clone`, `Drop`, `Hash` and `Eq` of rows and keys must not panic while a change is undone.
#![cfg_attr(docsrs, feature(doc_cfg))]

mod map;
mod sorted;
mod store;
mod table;
mod value;

pub use map::{Map, MapTx};
pub use sorted::{SortedMap, SortedMapTx};
pub use store::{Kept, Plans, Store};
pub use table::{Table, TableTx};
pub use value::{Value, ValueTx};

use std::fmt;

/// What a row, or a whole state, must always respect. Implement it once; every change is checked.
///
/// The default accepts everything. Numbers, `bool`, `char` and strings have no rule of their own.
pub trait Rule {
    /// `Err` with the name of the rule if it is broken.
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
    /// What to say besides the name of the rule: usually the values that broke it. See [`Broken::details`].
    ///
    /// Only called once a rule is broken, on the values that broke it, just before they are undone.
    fn details(&self) -> Option<String> {
        None
    }
}

macro_rules! no_rule {
    ($($t:ty),*) => { $(impl Rule for $t {})* };
}
no_rule!(
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    f32,
    f64,
    bool,
    char,
    (),
    String,
    &'static str
);

/// Nothing breaks no rule; something respects its own.
impl<T: Rule> Rule for Option<T> {
    fn check(&self) -> Result<(), &'static str> {
        self.as_ref().map_or(Ok(()), T::check)
    }
    fn details(&self) -> Option<String> {
        self.as_ref().and_then(T::details)
    }
}

/// Checks the rule of a row found by key.
fn check_row<K: fmt::Debug, T: Rule>(key: &K, row: &T) -> Result<(), Broken> {
    check(row).map_err(|b| b.in_row(Row::Key(format!("{key:?}"))))
}

/// A rule was broken, so the change was undone.
///
/// ```
/// use evamant::{state, Broken, Map, Rule, Store};
///
/// #[derive(Clone)]
/// struct Account { balance: i64 }
/// impl Rule for Account {
///     fn check(&self) -> Result<(), &'static str> {
///         if self.balance >= 0 { Ok(()) } else { Err("no debt") }
///     }
///     fn details(&self) -> Option<String> {
///         Some(format!("balance {}", self.balance))
///     }
/// }
/// state! { struct Bank as BankTx { accounts: Map<&'static str, Account> } }
/// impl Rule for Bank {}
///
/// let bank = Store::new(Bank { accounts: Map::from_iter([("ann", Account { balance: 10 })]) })?;
/// let broken = bank
///     .atomic(|b| { b.accounts.get_mut("ann").unwrap().balance -= 15; Ok::<_, Broken>(()) })
///     .unwrap_err();
/// assert_eq!(broken.rule(), "no debt");
/// assert_eq!(broken.place(), r#"accounts["ann"]"#);
/// assert_eq!(broken.details(), Some("balance -5"));
/// assert_eq!(broken.to_string(), r#"rule broken: no debt, in accounts["ann"] (balance -5)"#);
/// # Ok::<(), Broken>(())
/// ```
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Broken {
    rule: &'static str,
    details: Option<String>,
    // Where. Not a text yet: many refusals are never read, and this is noted while the lock is held.
    row: Row,
    field: &'static str,
    /// States around the field, the closest first.
    around: Vec<&'static str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Row {
    None,
    Number(usize),
    Key(String),
}

impl Broken {
    /// Name of the rule, as given by [`Rule::check`]. The one to compare with in a program.
    pub fn rule(&self) -> &'static str {
        self.rule
    }
    /// What [`Rule::details`] had to say.
    pub fn details(&self) -> Option<&str> {
        self.details.as_deref()
    }
    /// Which value broke it, such as `accounts["ann"]` or `rods[3]`. Empty for a rule of the whole state.
    ///
    /// To be read by a person. It holds the key of the row: mind where you show it.
    pub fn place(&self) -> String {
        let mut place = String::new();
        for state in self.around.iter().rev() {
            place += state;
            place += ".";
        }
        place += self.field;
        match &self.row {
            Row::None => {}
            Row::Number(i) => place += &format!("[{i}]"),
            Row::Key(key) => place += &format!("[{key}]"),
        }
        place
    }
    fn in_row(self, row: Row) -> Self {
        Broken { row, ..self }
    }
    #[doc(hidden)]
    pub fn in_field(mut self, name: &'static str) -> Self {
        if self.field.is_empty() {
            self.field = name;
        } else {
            self.around.push(name);
        }
        self
    }
}

/// Checks the rule of one value.
#[doc(hidden)]
#[inline]
pub fn check<T: Rule>(value: &T) -> Result<(), Broken> {
    value.check().map_err(|rule| Broken { rule, details: value.details(), row: Row::None, field: "", around: vec![] })
}
impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "rule broken: {}", self.rule)?;
        let place = self.place();
        if !place.is_empty() {
            write!(f, ", in {place}")?;
        }
        self.details().map_or(Ok(()), |d| write!(f, " ({d})"))
    }
}
impl std::error::Error for Broken {}

/// Something whose changes can be undone: [`Table`], [`Map`], [`SortedMap`], [`Value`], and what [`state!`] defines.
///
/// Not meant to be implemented by hand: a mistake here breaks the promises of the crate.
pub trait Part {
    /// How the part is changed inside [`Store::atomic`].
    type Tx<'a>
    where
        Self: 'a;
    #[doc(hidden)]
    fn tx(&mut self) -> Self::Tx<'_>;
    /// Rules of what has changed since the last `commit` or `rollback`.
    #[doc(hidden)]
    fn check_changes(&self) -> Result<(), Broken>;
    /// Rules of everything.
    #[doc(hidden)]
    fn check_all(&self) -> Result<(), Broken>;
    #[doc(hidden)]
    fn rollback(&mut self);
    /// Forgets the old values.
    #[doc(hidden)]
    fn commit(&mut self);
}

/// A state made by [`state!`], which a [`Store`] can hold.
pub trait State: Part + Rule {
    #[doc(hidden)]
    fn take_actions(tx: Self::Tx<'_>) -> Actions;
}

#[doc(hidden)]
pub type Actions = Vec<Box<dyn FnOnce()>>;

/// Defines a state, and the type used to change it.
///
/// ```
/// # use evamant::{state, Rule, Table, Value};
/// state! {
///     /// Everything the game knows.
///     #[derive(Debug)]
///     pub struct Game as GameTx {
///         pub scores: Table<u32>,
///         pub round: Value<u32>,
///     }
/// }
/// impl Rule for Game {} // or a rule about the whole state, checked at every change
/// ```
///
/// Every field is a [`Table`], a [`Map`], a [`SortedMap`], a [`Value`], or another state. Anything else does not
/// compile, because it could not be undone.
///
/// Inside [`Store::atomic`], the closure receives `&mut GameTx`, with the same fields and one method:
/// `on_commit(action)`. The action runs once the change is certain and the lock is released, or
/// never. That is the place for messages and files.
#[macro_export]
macro_rules! state {
    ($(#[$meta:meta])* $vis:vis struct $name:ident as $tx:ident {
        $($(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty),* $(,)?
    }) => {
        $(#[$meta])*
        $vis struct $name {
            $($(#[$fmeta])* $fvis $field: $ty,)*
        }

        #[doc = concat!("Changes to a [`", stringify!($name), "`] in progress.")]
        #[allow(non_snake_case)]
        $vis struct $tx<'tx> {
            $($(#[$fmeta])* $fvis $field: <$ty as $crate::Part>::Tx<'tx>,)*
            __actions: $crate::Actions,
            __life: ::std::marker::PhantomData<&'tx ()>,
        }

        #[allow(dead_code)]
        impl $tx<'_> {
            /// Runs `action` once the change is certain and the lock is released, or never.
            $vis fn on_commit(&mut self, action: impl FnOnce() + 'static) {
                self.__actions.push(::std::boxed::Box::new(action));
            }
        }

        impl $crate::Part for $name {
            type Tx<'tx> = $tx<'tx>;
            fn tx(&mut self) -> $tx<'_> {
                $tx {
                    $($field: $crate::Part::tx(&mut self.$field),)*
                    __actions: ::std::vec::Vec::new(),
                    __life: ::std::marker::PhantomData,
                }
            }
            fn check_changes(&self) -> ::std::result::Result<(), $crate::Broken> {
                $($crate::Part::check_changes(&self.$field)
                    .map_err(|b| b.in_field(::std::stringify!($field)))?;)*
                $crate::check(self)
            }
            fn check_all(&self) -> ::std::result::Result<(), $crate::Broken> {
                $($crate::Part::check_all(&self.$field)
                    .map_err(|b| b.in_field(::std::stringify!($field)))?;)*
                $crate::check(self)
            }
            fn rollback(&mut self) {
                $($crate::Part::rollback(&mut self.$field);)*
            }
            fn commit(&mut self) {
                $($crate::Part::commit(&mut self.$field);)*
            }
        }

        impl $crate::State for $name {
            fn take_actions(tx: $tx<'_>) -> $crate::Actions {
                #[allow(unused_mut)]
                let mut actions = tx.__actions;
                actions
            }
        }
    };
}

/// ```compile_fail,E0277
/// evamant::state! { struct S as STx { plain: Vec<i32> } } // can't be undone
/// impl evamant::Rule for S {}
/// ```
/// ```compile_fail,E0308
/// # use evamant::*;
/// state! { struct S as STx { t: Table<i32> } }
/// impl Rule for S {}
/// let s = Store::new(S { t: Table::new() }).unwrap();
/// s.atomic(|s| { s.t = Table::new(); Ok::<_, Broken>(()) }); // would lose the journal
/// ```
/// ```compile_fail,E0596
/// # use evamant::*;
/// state! { struct S as STx { t: Table<i32> } }
/// impl Rule for S {}
/// let s = Store::new(S { t: Table::from(vec![1]) }).unwrap();
/// s.read(|s| s.t.iter_mut()); // reading is only reading
/// ```
/// ```compile_fail
/// # use evamant::*;
/// state! { struct S as STx { t: Table<i32> } }
/// impl Rule for S {}
/// let s = Store::new(S { t: Table::from(vec![1]) }).unwrap();
/// let mut kept = None;
/// s.atomic(|s| { kept = Some(&mut s.t[0]); Ok::<_, Broken>(()) }); // would outlive the change
/// ```
#[cfg(doctest)]
struct Refused;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
