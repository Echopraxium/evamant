use crate::{Actions, Broken, Part, State};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError, RwLock, RwLockWriteGuard, TryLockError};

/// A state shared between threads. See the [crate] documentation.
pub struct Store<S> {
    state: RwLock<S>,
    /// Thread inside `atomic`, or 0. Only used to turn a deadlock into a panic.
    writer: AtomicUsize,
    /// Threads waiting to change the state. New readers let them pass, by waiting for `door`: otherwise a
    /// thread that reads in a loop takes the lock back before they wake up.
    waiting: AtomicUsize,
    door: Mutex<()>,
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

impl<S: State> Attempt<'_, S> {
    /// Changes the state and checks the rules. After an error, the change is still to be undone.
    fn change<R, E: From<Broken>>(
        &mut self,
        f: impl for<'a> FnOnce(&mut S::Tx<'a>) -> Result<R, E>,
    ) -> Result<(R, Actions), E> {
        let mut tx = self.state.tx();
        let r = f(&mut tx)?;
        let actions = S::take_actions(tx);
        self.state.check_changes()?;
        Ok((r, actions))
    }

    /// Keeps the change, releases the lock, then runs what was waiting for it.
    fn keep(mut self, actions: Actions) {
        self.keep = true;
        drop(self);
        for action in actions {
            action();
        }
    }
}

impl<S: State> Store<S> {
    /// Fails if a rule is broken already.
    pub fn new(state: S) -> Result<Self, Broken> {
        state.check_all()?;
        Ok(Store {
            state: RwLock::new(state),
            writer: AtomicUsize::new(0),
            waiting: AtomicUsize::new(0),
            door: Mutex::new(()),
        })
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
        let mut attempt = self.lock();
        let (r, actions) = attempt.change(f)?;
        attempt.keep(actions);
        Ok(r)
    }

    /// Several ways to change the state: the first that is not refused is kept.
    ///
    /// Nothing happens before [`Plans::run`]. Each plan is a whole [`atomic`](Store::atomic) change, with
    /// the same rules. If it is refused, it is undone, and the next plan starts from the state as it was.
    /// The lock is held from the first plan to the last: no other thread acts in between.
    ///
    /// ```
    /// use evamant::{state, Broken, Rule, Store, Value};
    /// #[derive(Clone)]
    /// struct Stock(u32);
    /// impl Rule for Stock {
    ///     fn check(&self) -> Result<(), &'static str> {
    ///         if self.0 <= 10 { Ok(()) } else { Err("full") }
    ///     }
    /// }
    /// state! { struct Shop as ShopTx { stock: Value<Stock> } }
    /// impl Rule for Shop {}
    ///
    /// let shop = Store::new(Shop { stock: Stock(7).into() })?;
    /// let kept = shop
    ///     .plan(|s| { s.stock.0 += 5; Ok::<_, Broken>(5) })
    ///     .or(|s, _refusal| { let room = 10 - s.stock.0; s.stock.0 += room; Ok(room) })
    ///     .run()?;
    /// assert_eq!((kept.plan, kept.value), (1, 3)); // the fallback, and what it returned
    /// # Ok::<(), Broken>(())
    /// ```
    pub fn plan<'p, R, E: From<Broken>>(
        &'p self,
        f: impl for<'a> FnOnce(&mut S::Tx<'a>) -> Result<R, E> + 'p,
    ) -> Plans<'p, S, R, E> {
        Plans { store: self, first: Box::new(f), others: vec![] }
    }

    fn lock(&self) -> Attempt<'_, S> {
        self.not_inside();
        // Going on after a panic is right: the change in progress has been undone.
        let state = match self.state.try_write() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => self.wait_to_write(),
        };
        self.writer.store(thread_id(), Relaxed);
        Attempt { state, writer: &self.writer, keep: false }
    }

    /// Reads the state, as it was at one instant. Several threads can read at once; writers wait.
    ///
    /// # Panics
    ///
    /// If called inside `atomic` on the same store. A `read` inside a `read` may block forever.
    pub fn read<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        self.not_inside();
        self.let_writers_pass();
        f(&self.state.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Gives the state back.
    pub fn into_inner(self) -> S {
        self.state.into_inner().unwrap_or_else(PoisonError::into_inner)
    }

    /// If readers hold the lock, waits for those of the moment, not for those who come next.
    fn wait_to_write(&self) -> RwLockWriteGuard<'_, S> {
        if self.writer.load(Relaxed) != 0 {
            return self.state.write().unwrap_or_else(PoisonError::into_inner);
        }
        self.waiting.fetch_add(1, Relaxed);
        // One is enough to keep readers back; writers don't wait for each other here.
        let door = self.door.try_lock();
        let state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        drop(door);
        self.waiting.fetch_sub(1, Relaxed);
        state
    }

    /// Only a matter of speed: see `examples/delays.rs`.
    fn let_writers_pass(&self) {
        if self.waiting.load(Relaxed) > 0 {
            drop(self.door.lock().unwrap_or_else(PoisonError::into_inner));
        }
    }

    fn not_inside(&self) {
        // Another thread's number may be read late, but never one's own.
        assert!(
            self.writer.load(Relaxed) != thread_id(),
            "store used inside its own `atomic`: use the argument of the closure"
        );
    }
}

type First<'p, S, R, E> = Box<dyn for<'a> FnOnce(&mut <S as Part>::Tx<'a>) -> Result<R, E> + 'p>;
type Other<'p, S, R, E> = Box<dyn for<'a> FnOnce(&mut <S as Part>::Tx<'a>, E) -> Result<R, E> + 'p>;

/// A change and its fallbacks, in order. See [`Store::plan`].
#[must_use = "nothing happens before `run`"]
pub struct Plans<'p, S: State, R, E> {
    store: &'p Store<S>,
    first: First<'p, S, R, E>,
    others: Vec<Other<'p, S, R, E>>,
}

/// What [`Plans::run`] kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept<R> {
    /// What the plan returned.
    pub value: R,
    /// Which plan it was. 0 is the first; anything else is a fallback, which may deserve a warning.
    pub plan: usize,
}

impl<'p, S: State, R, E: From<Broken>> Plans<'p, S, R, E> {
    /// What to do if every plan so far is refused.
    ///
    /// `f` receives the last refusal. If a fallback makes no sense for it, return it: `Err(refusal)`.
    pub fn or(mut self, f: impl for<'a> FnOnce(&mut S::Tx<'a>, E) -> Result<R, E> + 'p) -> Self {
        self.others.push(Box::new(f));
        self
    }

    /// Tries each plan in turn. If all are refused, nothing has changed, and the last refusal is returned.
    ///
    /// A panic is a bug, not a refusal: it undoes the change and goes on, without trying another plan.
    ///
    /// # Panics
    ///
    /// If called inside `atomic` on the same store, or inside a plan.
    pub fn run(self) -> Result<Kept<R>, E> {
        let mut attempt = self.store.lock();
        let mut result = attempt.change(self.first);
        let mut plan = 0;
        for f in self.others {
            let Err(refusal) = result else { break };
            attempt.state.rollback();
            result = attempt.change(|tx| f(tx, refusal));
            plan += 1;
        }
        let (value, actions) = result?;
        attempt.keep(actions);
        Ok(Kept { value, plan })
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
