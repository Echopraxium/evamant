use crate::{Broken, State};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{PoisonError, RwLock, RwLockWriteGuard};

/// A state shared between threads. See the [crate] documentation.
pub struct Store<S> {
    state: RwLock<S>,
    /// Thread inside `atomic`, or 0. Only used to turn a deadlock into a panic.
    writer: AtomicUsize,
}

/// A number for each thread, never 0.
fn thread_id() -> usize {
    thread_local!(static MARK: u8 = const { 0 });
    MARK.with(|m| m as *const u8 as usize)
}

/// Undoes the change when dropped, unless told to keep it: a panic undoes too.
struct Attempt<'a, S: State> {
    state: RwLockWriteGuard<'a, S>,
    writer: &'a AtomicUsize,
    keep: bool,
}

impl<S: State> Drop for Attempt<'_, S> {
    fn drop(&mut self) {
        self.writer.store(0, Relaxed);
        if self.keep {
            self.state.commit();
        } else {
            self.state.rollback();
        }
    }
}

impl<S: State> Store<S> {
    /// Fails if a rule is broken already.
    pub fn new(state: S) -> Result<Self, Broken> {
        state.check_all().map_err(Broken)?;
        Ok(Store { state: RwLock::new(state), writer: AtomicUsize::new(0) })
    }

    /// Changes the state, whole or not at all.
    ///
    /// The change is undone if `f` returns `Err`, if it panics, or if a rule is broken at the end.
    /// `E` is your type of error; it must be able to hold a [`Broken`]. Use `Broken` itself if you
    /// have no other error.
    ///
    /// # Panics
    ///
    /// If called inside `atomic` on the same store: there would be no answer but to wait forever.
    pub fn atomic<R, E: From<Broken>>(&self, f: impl for<'a> FnOnce(&mut S::Tx<'a>) -> Result<R, E>) -> Result<R, E> {
        self.not_inside();
        // Going on after a panic is right: the change in progress has been undone.
        let state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        self.writer.store(thread_id(), Relaxed);
        let mut attempt = Attempt { state, writer: &self.writer, keep: false };
        let mut tx = attempt.state.tx();
        let r = f(&mut tx)?;
        let actions = S::take_actions(tx);
        attempt.state.check_changes().map_err(|rule| E::from(Broken(rule)))?;
        attempt.keep = true;
        drop(attempt);
        for action in actions {
            action();
        }
        Ok(r)
    }

    /// Reads the state, as it was at one instant. Several threads can read at once; writers wait.
    ///
    /// # Panics
    ///
    /// If called inside `atomic` on the same store. A `read` inside a `read` may block forever.
    pub fn read<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        self.not_inside();
        f(&self.state.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Gives the state back.
    pub fn into_inner(self) -> S {
        self.state.into_inner().unwrap_or_else(PoisonError::into_inner)
    }

    fn not_inside(&self) {
        // Another thread's number may be read late, but never one's own.
        assert!(
            self.writer.load(Relaxed) != thread_id(),
            "store used inside its own `atomic`: use the argument of the closure"
        );
    }
}

impl<S: State + fmt::Debug> fmt::Debug for Store<S> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.state.try_read() {
            Ok(s) => f.debug_tuple("Store").field(&*s).finish(),
            Err(_) => f.write_str("Store(<in use>)"),
        }
    }
}
