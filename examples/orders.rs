//! The market of a space station: buy and sell orders, money and goods held while an order is open,
//! fees, cancellation. Four traders at once.
//!
//! No function below checks a balance or a stock. The rules do, and undo the whole operation.
//!
//! cargo run --release --example orders
use evamant::{state, Broken, Map, Rule, Store, Table, Value};
use std::{fmt, sync::mpsc, thread, time::Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Buy,
    Sell,
}

#[derive(Clone)]
struct Trader {
    money: i64,
    goods: i64,
}
impl Rule for Trader {
    fn check(&self) -> Result<(), &'static str> {
        if self.money < 0 {
            return Err("not enough money");
        }
        if self.goods < 0 {
            return Err("not enough goods");
        }
        Ok(())
    }
}

/// An open order. It holds what its owner has promised: money to buy, or goods to sell.
#[derive(Clone)]
struct Order {
    owner: usize,
    side: Side,
    price: i64,
    left: i64,
    money: i64,
}
impl Rule for Order {
    fn check(&self) -> Result<(), &'static str> {
        if self.price <= 0 {
            return Err("price above zero");
        }
        if self.left <= 0 {
            return Err("quantity above zero");
        }
        let promised = if self.side == Side::Buy { self.price * self.left } else { 0 };
        if self.money != promised {
            return Err("order holds what it promises");
        }
        Ok(())
    }
}

state! {
    struct Station as StationTx {
        traders: Table<Trader>,
        orders: Map<u64, Order>,
        last_order: Value<u64>,
        fees: Value<i64>,
    }
}
impl Rule for Station {}

#[derive(Debug)]
enum Error {
    NoSuchOrder,
    NotYours,
    Rule(Broken),
}
impl From<Broken> for Error {
    fn from(b: Broken) -> Self {
        Error::Rule(b)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NoSuchOrder => f.write_str("no such order"),
            Error::NotYours => f.write_str("this order is not yours"),
            Error::Rule(b) => b.fmt(f),
        }
    }
}

/// A sale that really happened.
struct Sale {
    goods: i64,
    price: i64,
}

/// Trades with the best orders of the other side, then opens an order for the rest.
/// Returns its number, if there is a rest.
fn place(
    station: &Store<Station>,
    sales: &mpsc::Sender<Sale>,
    me: usize,
    side: Side,
    price: i64,
    goods: i64,
) -> Result<Option<u64>, Error> {
    station.atomic(|s| {
        let fee = price * goods / 100;
        s.traders[me].money -= fee;
        *s.fees += fee;
        let mut left = goods;
        while left > 0 {
            let good = |o: &Order| {
                o.side != side && o.owner != me && if side == Side::Buy { o.price <= price } else { o.price >= price }
            };
            let best = s.orders.iter().filter(|(_, o)| good(o));
            let best = best.min_by_key(|(id, o)| (if side == Side::Buy { o.price } else { -o.price }, **id));
            let Some((&id, _)) = best else { break };
            left -= trade(s, sales, me, id, left);
        }
        if left == 0 {
            return Ok(None);
        }
        let money = match side {
            Side::Buy => {
                s.traders[me].money -= price * left;
                price * left
            }
            Side::Sell => {
                s.traders[me].goods -= left;
                0
            }
        };
        *s.last_order += 1;
        let id = *s.last_order;
        s.orders.insert(id, Order { owner: me, side, price, left, money });
        Ok(Some(id))
    })
}

/// Trades with one open order, and returns the quantity. Part of a larger change.
fn trade(s: &mut StationTx, sales: &mpsc::Sender<Sale>, me: usize, id: u64, wanted: i64) -> i64 {
    let order = s.orders.get_mut(&id).expect("just found");
    let (goods, price, other, side) = (wanted.min(order.left), order.price, order.owner, order.side);
    // What the order promised comes out of the order; the rest, out of my pocket.
    order.left -= goods;
    if side == Side::Buy {
        order.money -= goods * price;
        s.traders[me].goods -= goods;
    } else {
        s.traders[me].money -= goods * price;
    }
    if s.orders.get(&id).is_some_and(|o| o.left == 0) {
        s.orders.remove(&id);
    }
    let (buyer, seller) = if side == Side::Buy { (other, me) } else { (me, other) };
    let tax = goods * price * 2 / 100;
    s.traders[seller].money += goods * price - tax;
    s.traders[buyer].goods += goods;
    *s.fees += tax;
    // Sent only if the whole operation is kept.
    let sales = sales.clone();
    s.on_commit(move || drop(sales.send(Sale { goods, price })));
    goods
}

/// Gives back what the order holds. The fee is lost.
fn cancel(station: &Store<Station>, me: usize, id: u64) -> Result<(), Error> {
    station.atomic(|s| {
        let order = s.orders.remove(&id).ok_or(Error::NoSuchOrder)?;
        if order.owner != me {
            return Err(Error::NotYours);
        } // the removal is undone
        s.traders[me].money += order.money;
        if order.side == Side::Sell {
            s.traders[me].goods += order.left;
        }
        Ok(())
    })
}

/// All the money and all the goods, wherever they are.
fn totals(s: &Station) -> (i64, i64) {
    let held = |(_, o): (&u64, &Order)| if o.side == Side::Sell { o.left } else { 0 };
    let money =
        s.traders.iter().map(|t| t.money).sum::<i64>() + s.orders.iter().map(|(_, o)| o.money).sum::<i64>() + *s.fees;
    (money, s.traders.iter().map(|t| t.goods).sum::<i64>() + s.orders.iter().map(held).sum::<i64>())
}

fn main() {
    let traders = vec![Trader { money: 5_000_000, goods: 5_000 }; 4];
    let station =
        Store::new(Station { traders: traders.into(), orders: Map::new(), last_order: 0.into(), fees: 0.into() })
            .unwrap();
    let start = station.read(totals);
    let (sales, received) = mpsc::channel();

    // Step by step.
    let id = place(&station, &sales, 0, Side::Sell, 50, 10).unwrap().unwrap();
    println!("trader 1 cancels it:      {}", cancel(&station, 1, id).unwrap_err());
    println!("trader 1 buys 1,000,000:  {}", place(&station, &sales, 1, Side::Buy, 60, 1_000_000).unwrap_err());
    println!("order still there:        {}", station.read(|s| s.orders[&id].left == 10));
    println!("trader 1 buys 4:          {:?}", place(&station, &sales, 1, Side::Buy, 60, 4).unwrap());
    println!("left in the order:        {}", station.read(|s| s.orders[&id].left));
    cancel(&station, 0, id).unwrap();

    // All at once.
    const TURNS: usize = 50_000;
    let clock = Instant::now();
    let refused: usize = thread::scope(|scope| {
        let tasks: Vec<_> = (0..4usize)
            .map(|me| {
                let (station, sales) = (&station, sales.clone());
                scope.spawn(move || {
                    let (mut x, mut refused, mut mine) = (me as u64 + 1, 0, Vec::new());
                    for turn in 0..TURNS {
                        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        let (a, price, goods) =
                            ((x >> 60) as u32, 40 + (x >> 33) as i64 % 20, 1 + (x >> 45) as i64 % 30);
                        let side = if a % 2 == 0 { Side::Buy } else { Side::Sell };
                        match place(station, &sales, me, side, price, goods) {
                            Ok(id) => mine.extend(id),
                            Err(_) => refused += 1,
                        }
                        if mine.len() > 20 {
                            let _ = cancel(station, me, mine.remove(0));
                        }
                        if turn % 1000 == 0 {
                            assert_eq!(station.read(totals), start);
                        }
                    }
                    refused
                })
            })
            .collect();
        tasks.into_iter().map(|t| t.join().unwrap()).sum()
    });
    let time = clock.elapsed();
    drop(sales);
    let (count, goods, money) =
        received.iter().fold((0, 0, 0), |t, s| (t.0 + 1, t.1 + s.goods, t.2 + s.goods * s.price));
    println!("\n{} orders placed, {refused} refused, {count} sales: {goods} goods for {money}", 4 * TURNS - refused);
    println!(
        "{:.1} us per turn, {} orders still open",
        time.as_micros() as f64 / (4 * TURNS) as f64,
        station.read(|s| s.orders.len())
    );
    println!("money and goods: {:?}, at the start: {start:?}", station.read(totals));
    assert_eq!(station.read(totals), start);
}
