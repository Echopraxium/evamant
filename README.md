# evamant

In-memory state shared between threads, where **every change is kept whole or undone whole**, and
where **rules declared once can't be bypassed**.

The A, C and I of ACID. No D: nothing is saved to disk.

```rust
use evamant::{state, Broken, Map, Rule, Store, Value};

#[derive(Clone)]
struct Account { balance: i64 }

impl Rule for Account {
    fn check(&self) -> Result<(), &'static str> {
        if self.balance >= 0 { Ok(()) } else { Err("no debt") }
    }
}

state! {
    struct Bank as BankTx {
        accounts: Map<&'static str, Account>,
        fees: Value<i64>,
    }
}
impl Rule for Bank {}

fn transfer(bank: &Store<Bank>, from: &str, to: &str, amount: i64) -> Result<(), Broken> {
    bank.atomic(|b| {
        b.accounts.get_mut(from).unwrap().balance -= amount + 1; // no check: the rule does it
        b.accounts.get_mut(to).unwrap().balance += amount;
        *b.fees += 1;
        Ok(())
    })
}
```

If the balance would go below zero, `transfer` returns an error and nothing has changed: not the
balances, not the fees. The same goes if the closure returns `Err`, or panics.

The error says which rule, where, and why if the rule has a `details` method:

```text
rule broken: no debt, in accounts["ann"] (balance -5)
```

## Fallbacks

A chain of plans: the first that is not refused is kept.

```rust,ignore
let kept = store
    .plan(|s| show(s, frame))
    .or(|s, refusal| repeat_last(s))
    .or(|s, refusal| show_black(s))
    .run()?;
if kept.plan > 0 { /* a fallback: worth a warning */ }
```

Each plan is a whole change, with the same rules. A refused plan is undone before the next one starts, and
no other thread acts in between. If all are refused, nothing has changed.

## Why not a `Mutex`?

A `Mutex` prevents two threads from changing the data at once. It does nothing if the code forgets a
check, returns halfway through a change, or panics and leaves the data half changed.

| | `Mutex<T>` | `evamant` |
|---|---|---|
| A check is forgotten | wrong data, silently | refused by the rule |
| `return Err(..)` halfway | half a change stays | undone |
| Panic halfway | half a change stays, lock poisoned | undone, store usable |
| Messages and files | sent even if the change fails | wait in `on_commit` |

It can't catch a rule that nobody declared, nor an operation that returns `Ok` halfway.

## What it costs

Old values go to a journal just before they change, and only changed rows are checked. The cost depends
on what an operation changes, not on the size of the state. In `examples/market.rs`, a sale changing 2
rows among 100,000 takes about 40 ns with one thread and 130 ns with four (2-core machine).

```sh
cargo run --release --example market
```

| To keep | Use | Like |
|---|---|---|
| rows in order, found by number | `Table` | `Vec` |
| rows found by key | `Map` | `HashMap` |
| rows sorted by key: first, last, ranges | `SortedMap` | `BTreeMap` |
| a single value | `Value` | the value |

`examples/orders.rs` is a larger program: a station market with buy and sell orders, money held while an
order is open, fees, cancellation, and messages sent only for what really happened.

`examples/oven.rs` is a short one: an order to heat, judged again when it is applied, and refused if a surprise
has made it useless. Once started, every new measure judges it again: heat less, pause, start again, stop. If the oven
can't do what is asked, it falls back on full power.

`examples/reactor.rs` is a toy nuclear plant: pumps that break, operators who don't check what the others do,
an emergency stop. It shows how to keep a fact that breaks a rule: change the decision in the same step.

## With tokio

Nothing special to do, and `evamant` needs no other crate. The closure given to `atomic` can't contain an
`.await`, so the lock is never held while a task waits. After an `.await`, what was read before may be out of
date: check it again inside `atomic`, or let the rules do it. See `tokio-example/`: a thousand tasks, a
hundred seats.

## On time?

The lock is short, but it is a lock: a change waits for the others, and the system may stop a thread at the
wrong moment. `examples/delays.rs` measures it, for a change of 2 rows among 100,000. Half of the changes
take less than the first number; the second is the worst of 50,000:

| Meanwhile | Windows, 6 cores (i5-11400H) | Linux, 2 cores (virtual machine) |
|---|---|---|
| nothing | 0.2 µs, 0.2 ms | 0.2 µs, 0.02 ms |
| another thread changes non-stop | 0.4 µs, 0.2 ms | 0.5 µs, 0.9 ms |
| three threads change non-stop | 0.8 µs, 0.3 ms | 0.5 µs, 8.4 ms |
| another thread reads all the rows non-stop | 4.8 µs, 0.2 ms | 23 µs, 1.2 ms |
| three threads read all the rows non-stop | 17 µs, 1.7 ms | 0.2 µs, 8.0 ms |

Reading all the rows takes 13 µs on both. With more busy threads than cores, the wait is mostly for a core.

Good for a server, a game, a control panel. Not for a loop that must never be late (sound, motors): keep that
loop out of the store, and send it copies.

## Limits

- **One lock** for the whole state. Readers run together, but a long read delays writers.
- **Memory only.** Nothing is saved to disk.
- Only the state is undone, not the outside world: use `on_commit`.
- Rows must be `Clone`, and big rows cost more, since a changed row is copied whole.
- Rows that change through `&self` (`Cell`, `Mutex`, atomics) escape the journal.

## See also

- [`stm`](https://crates.io/crates/stm): transactions that run side by side and retry, without rules.
- [`ena`](https://crates.io/crates/ena): the journal used inside the Rust compiler.
- [`imbl`](https://crates.io/crates/imbl): collections that are cheap to copy, better if long reads
  must not delay writers.

## The name

*Adamant*: the unbreakable stone of legends, from a Greek word for "untamed". It starts with Adam, so this one
starts with Eve.

## Status

Young. No `unsafe`, no dependency. Tested against a simple model with 60,000 random changes, and with
[cargo-mutants](https://mutants.rs), which puts bugs in the library to see whether the tests notice:
none goes unseen.

Written by Echopraxium with the collaboration of Claude AI. MIT license.
