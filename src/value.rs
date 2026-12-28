use crate::{check, Broken, Part, Rule};
use std::fmt;
use std::ops::{Deref, DerefMut};

/// A single value whose changes can be undone. Read it with `*value`.
#[derive(Clone, Default)]
pub struct Value<T> {
    now: T,
    before: Option<T>,
}

impl<T> Value<T> {
    /// A value.
    pub fn new(now: T) -> Self {
        Value { now, before: None }
    }
    /// The value itself.
    pub fn into_inner(self) -> T {
        self.now
    }
}
impl<T> From<T> for Value<T> {
    fn from(now: T) -> Self {
        Value::new(now)
    }
}
impl<T> Deref for Value<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.now
    }
}
impl<T: fmt::Debug> fmt::Debug for Value<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.now.fmt(f)
    }
}
impl<T: PartialEq> PartialEq for Value<T> {
    fn eq(&self, other: &Self) -> bool {
        self.now == other.now
    }
}
impl<T: Eq> Eq for Value<T> {}

impl<T: Rule + Clone> Part for Value<T> {
    type Tx<'a>
        = ValueTx<'a, T>
    where
        T: 'a;
    fn tx(&mut self) -> ValueTx<'_, T> {
        ValueTx { value: self }
    }
    fn check_changes(&self) -> Result<(), Broken> {
        if self.before.is_some() {
            check(&self.now)
        } else {
            Ok(())
        }
    }
    fn check_all(&self) -> Result<(), Broken> {
        check(&self.now)
    }
    fn rollback(&mut self) {
        if let Some(old) = self.before.take() {
            self.now = old;
        }
    }
    fn commit(&mut self) {
        self.before = None;
    }
}

/// Changes to a [`Value`] in progress: `*value += 1`.
pub struct ValueTx<'a, T> {
    value: &'a mut Value<T>,
}
impl<T> Deref for ValueTx<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value.now
    }
}
impl<T: Clone> DerefMut for ValueTx<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        if self.value.before.is_none() {
            self.value.before = Some(self.value.now.clone());
        }
        &mut self.value.now
    }
}
