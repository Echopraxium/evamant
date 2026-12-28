//! Four traders buy from each other at once. Nothing here checks a balance or a stock: the rules do.
//!
//! cargo run --release --example market
use evamant::{state, Broken, Rule, Store, Table, Value};
use std::time::Instant;

#[derive(Clone)]
struct Trader {
    money: i64,
    goods: i64,
}
impl Rule for Trader {
    fn check(&self) -> Result<(), &'static str> {
        if self.money < 0 {
            return Err("no debt");
        }
        if self.goods < 0 {
            return Err("goods in stock");
        }
        Ok(())
    }
}
state! {
    struct Market as MarketTx { traders: Table<Trader>, tax: Value<i64> }
}
impl Rule for Market {}

fn buy(market: &Store<Market>, buyer: usize, seller: usize, goods: i64, price: i64) -> Result<(), Broken> {
    market.atomic(|m| {
        let (cost, tax) = (goods * price, goods * price * 3 / 100);
        m.traders[buyer].money -= cost;
        m.traders[seller].money += cost - tax;
        m.traders[seller].goods -= goods;
        m.traders[buyer].goods += goods;
        *m.tax += tax;
        Ok(())
    })
}

fn main() {
    const TURNS: usize = 200_000;
    let traders = 100_000;
    let market =
        Store::new(Market { traders: vec![Trader { money: 200, goods: 10 }; traders].into(), tax: Value::new(0) })
            .unwrap();
    let start = Instant::now();
    let refused: usize = std::thread::scope(|s| {
        let tasks: Vec<_> = (1..5u64)
            .map(|t| {
                let market = &market;
                s.spawn(move || {
                    let (mut x, mut refused) = (t, 0);
                    for _ in 0..TURNS {
                        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        let (a, b) = ((x >> 33) as usize % traders, (x >> 20) as usize % traders);
                        refused += buy(market, a, b, (x >> 60) as i64, 1 + (x >> 50) as i64 % 40).is_err() as usize;
                    }
                    refused
                })
            })
            .collect();
        tasks.into_iter().map(|t| t.join().unwrap()).sum()
    });
    let time = start.elapsed().as_nanos() as usize / (4 * TURNS);
    market.read(|m| {
        println!("{} sales, {refused} refused, {time} ns each with 4 threads", 4 * TURNS - refused);
        println!("money: {} (started with {})", m.traders.iter().map(|t| t.money).sum::<i64>() + *m.tax, 200 * traders);
        println!("goods: {} (started with {})", m.traders.iter().map(|t| t.goods).sum::<i64>(), 10 * traders);
    });
    let start = Instant::now();
    for n in 0..1_000_000 {
        let _ = buy(&market, n % traders, (n * 7 + 1) % traders, 1, 5);
    }
    println!("{} ns each with 1 thread", start.elapsed().as_nanos() / 1_000_000);
}
