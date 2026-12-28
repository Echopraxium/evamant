//! How long a change takes, not on average but at worst: what matters when something must be on time.
//!
//! cargo run --release --example delays
use evamant::{state, Broken, Rule, Store, Table};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

state! { struct Numbers as NumbersTx { rows: Table<u64> } }
impl Rule for Numbers {}

const ROWS: usize = 100_000;

fn change(store: &Store<Numbers>, n: usize) {
    store
        .atomic(|s| {
            s.rows[n * 7919 % ROWS] += 1;
            s.rows[n * 104_729 % ROWS] += 1;
            Ok::<_, Broken>(())
        })
        .unwrap();
}

/// What another thread does, again and again.
type Other = dyn Fn(&Store<Numbers>, usize) + Sync;

/// One thread changes 2 rows every now and then, and measures. Meanwhile, `others` do what they want.
fn measure(name: &str, others: &[&Other]) {
    let store = Store::new(Numbers { rows: vec![0; ROWS].into() }).unwrap();
    let over = AtomicBool::new(false);
    let mut delays: Vec<Duration> = Vec::with_capacity(50_000);
    std::thread::scope(|s| {
        for other in others {
            s.spawn(|| (0..).take_while(|_| !over.load(Relaxed)).for_each(|n| other(&store, n)));
        }
        for n in 0..delays.capacity() {
            let pause = Instant::now();
            while pause.elapsed() < Duration::from_micros(20) {
                std::hint::spin_loop();
            }
            let start = Instant::now();
            change(&store, n);
            delays.push(start.elapsed());
        }
        over.store(true, Relaxed);
    });
    delays.sort();
    let at = |share: f64| format!("{:.1?}", delays[((delays.len() - 1) as f64 * share) as usize]);
    println!("{name:36} {:>9} {:>9} {:>9} {:>9}", at(0.5), at(0.99), at(0.999), at(1.0));
}

fn main() {
    println!("{:36} {:>9} {:>9} {:>9} {:>9}", "", "half", "99 %", "99.9 %", "worst");
    let write = |s: &Store<Numbers>, n| change(s, n);
    let read_all = |s: &Store<Numbers>, _| {
        std::hint::black_box(s.read(|s| s.rows.iter().sum::<u64>()));
    };
    let store = Store::new(Numbers { rows: vec![0; ROWS].into() }).unwrap();
    let start = Instant::now();
    (0..100).for_each(|n| read_all(&store, n));
    println!("(reading the 100,000 rows takes {:.1?})", start.elapsed() / 100);
    measure("alone", &[]);
    measure("another thread changes non-stop", &[&write]);
    measure("three others change non-stop", &[&write, &write, &write]);
    measure("another reads 100,000 rows non-stop", &[&read_all]);
    measure("three read 100,000 rows non-stop", &[&read_all, &read_all, &read_all]);
}
