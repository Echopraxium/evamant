//! Tickets for a concert, sold by a thousand tasks at once.
//!
//! Each customer looks at the seats, then waits for the bank. Meanwhile the others do the same: what a
//! customer has seen is out of date when the bank answers. Some give up while waiting.
//!
//! - No lock is held during an `.await`: the closure given to `atomic` can't contain one.
//! - After the `.await`, the change starts from what is true now, not from what was seen before.
//! - A task dropped while it waits leaves nothing half done.
//!
//! cargo run --release
use evamant::{state, Broken, Rule, Store, Value};
use std::{sync::Arc, time::Duration};
use tokio::{sync::mpsc, task::JoinSet, time};

const SEATS: usize = 100;
const PRICE: u64 = 30;

/// Names, in order of arrival.
#[derive(Clone, Default)]
struct Seats(Vec<usize>);
impl Rule for Seats {
    fn check(&self) -> Result<(), &'static str> {
        if self.0.len() <= SEATS {
            Ok(())
        } else {
            Err("one person per seat")
        }
    }
}
#[derive(Clone, Default)]
struct Waiting(Vec<usize>);
impl Rule for Waiting {}

state! {
    struct Concert as ConcertTx { seats: Value<Seats>, waiting: Value<Waiting>, money: Value<u64> }
}
impl Rule for Concert {
    fn check(&self) -> Result<(), &'static str> {
        if *self.money == self.seats.0.len() as u64 * PRICE {
            Ok(())
        } else {
            Err("every seat is paid, and nothing else")
        }
    }
}

enum Mail {
    Ticket,
    WaitingList,
}

async fn customer(concert: Arc<Store<Concert>>, name: usize, mail: mpsc::UnboundedSender<Mail>) {
    if concert.read(|c| c.seats.0.len()) == SEATS {
        return; // sold out: don't even ask the bank
    }
    // The bank takes its time.
    time::sleep(Duration::from_millis(5 + (name * 7919 % 40) as u64)).await;

    let (ticket, list) = (mail.clone(), mail);
    concert
        .plan(|c| {
            c.seats.0.push(name);
            *c.money += PRICE;
            // Sent once the seat is certain, or never.
            c.on_commit(move || drop(ticket.send(Mail::Ticket)));
            Ok::<_, Broken>(())
        })
        .or(|c, _full| {
            c.waiting.0.push(name);
            c.on_commit(move || drop(list.send(Mail::WaitingList)));
            Ok(())
        })
        .run()
        .expect("the waiting list has no limit");
}

#[tokio::main]
async fn main() {
    let empty = Concert { seats: Value::default(), waiting: Value::default(), money: 0.into() };
    let concert = Arc::new(Store::new(empty).unwrap());
    let (send, mut mail) = mpsc::unbounded_channel();

    let mut tasks = JoinSet::new();
    for name in 0..1000 {
        let customer = customer(concert.clone(), name, send.clone());
        // One in ten is in a hurry, and gives up while the bank is thinking.
        let patience = Duration::from_millis(if name % 10 == 0 { 15 } else { 60_000 });
        tasks.spawn(async move { time::timeout(patience, customer).await.is_err() });
    }
    drop(send);
    let mut gave_up = 0;
    while let Some(left) = tasks.join_next().await {
        gave_up += left.unwrap() as usize;
    }
    let (mut tickets, mut lists) = (0, 0);
    while let Some(m) = mail.recv().await {
        match m {
            Mail::Ticket => tickets += 1,
            Mail::WaitingList => lists += 1,
        }
    }

    concert.read(|c| {
        println!("{} seats sold, {} on the waiting list, {gave_up} gave up", c.seats.0.len(), c.waiting.0.len());
        println!("money: {} for {tickets} tickets sent", *c.money);
        assert_eq!((c.seats.0.len(), c.waiting.0.len()), (SEATS, 1000 - SEATS - gave_up));
        assert_eq!((tickets, lists), (SEATS, c.waiting.0.len()));
        assert_eq!(*c.money, SEATS as u64 * PRICE);
        assert!(gave_up > 0);
    });
}
