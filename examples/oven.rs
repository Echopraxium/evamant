//! An oven, and an order that a surprise makes useless: someone asks for more heat, but another source
//! of heat gets there first.
//!
//! An order says what it wants (a temperature, and when), not what to do (30 % more power). So it can be
//! judged again at the moment it is applied, on the latest measure. Then it stays open, and every new
//! measure judges it again: heat less, pause, start again, stop.
//!
//! cargo run --example oven
use evamant::{state, Broken, Kept, Rule, Store, Value};

/// What the sensor says. No rule here: a measure is a fact, refusing it would only hide it.
#[derive(Clone, Copy)]
struct Measure {
    /// Degrees.
    temperature: f64,
    /// Degrees per minute.
    speed: f64,
}
impl Rule for Measure {}

/// What we decide. Below zero, it cools.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Power(f64);
impl Rule for Power {
    fn check(&self) -> Result<(), &'static str> {
        if (-100.0..=100.0).contains(&self.0) {
            Ok(())
        } else {
            Err("power between -100 and 100 %")
        }
    }
}

state! {
    struct Oven as OvenTx { measure: Value<Measure>, power: Value<Power>, order: Value<Option<Order>> }
}
impl Rule for Oven {}
impl Rule for Order {}

/// "Be at `goal` degrees in `minutes`."
#[derive(Clone, Copy, PartialEq, Debug)]
struct Order {
    goal: f64,
    minutes: f64,
}

#[derive(Debug, PartialEq)]
enum Refused {
    /// It will happen without us.
    Useless,
    Rule(&'static str),
}
impl From<Broken> for Refused {
    fn from(b: Broken) -> Self {
        Refused::Rule(b.rule())
    }
}

/// Degrees per minute gained with 1 % more power.
const GAIN: f64 = 0.12;

/// Opens an order, and raises the power by what is missing, no more. Returns the new power.
///
/// If that is more than the oven can do, falls back on full power: late is better than never.
fn heat(oven: &Store<Oven>, order: &Order) -> Result<Kept<f64>, Refused> {
    oven.plan(|o| {
        // No measure can arrive between this forecast and the change of power.
        let forecast = o.measure.temperature + o.measure.speed * order.minutes;
        let missing = order.goal - forecast;
        if missing <= 0.0 {
            return Err(Refused::Useless);
        }
        o.power.0 += missing / order.minutes / GAIN;
        *o.order = Some(*order);
        Ok(o.power.0)
    })
    .or(|o, refusal| match refusal {
        Refused::Useless => Err(refusal), // no fallback for that
        Refused::Rule(_) => {
            o.power.0 = 100.0;
            *o.order = Some(*order);
            Ok(100.0)
        }
    })
    .run()
}

#[derive(Debug, PartialEq)]
enum Now {
    NoOrder,
    /// Heating, at this power.
    Heat(f64),
    /// The surprise does the work. The order stays open, in case it stops.
    Pause,
    /// Full power, and still not enough.
    Late,
    Done,
}

/// Records the measure of a new minute, and judges the open order again.
fn measured(oven: &Store<Oven>, measure: Measure) -> Result<Now, Broken> {
    oven.atomic(|o| {
        *o.measure = measure;
        let Some(order) = *o.order else { return Ok(Now::NoOrder) };
        if measure.temperature >= order.goal {
            *o.order = None;
            o.power.0 = 0.0;
            return Ok(Now::Done);
        }
        let minutes = (order.minutes - 1.0).max(1.0);
        *o.order = Some(Order { minutes, ..order });
        let missing = order.goal - (measure.temperature + measure.speed * minutes);
        let power = o.power.0 + missing / minutes / GAIN;
        // Limited here, not refused by the rule: a refusal would undo the measure too.
        o.power.0 = power.clamp(0.0, 100.0);
        Ok(match power {
            p if p <= 0.0 => Now::Pause,
            p if p > 100.0 => Now::Late,
            p => Now::Heat(p),
        })
    })
}

/// A small oven that loses heat, and a source that nobody expected from minute 3 to minute 6.
fn surprise_on_the_way(source: f64) -> Vec<Now> {
    let mut now = Measure { temperature: 60.0, speed: 0.0 };
    let oven = Store::new(Oven { measure: now.into(), power: Power(20.0).into(), order: None.into() }).unwrap();
    heat(&oven, &Order { goal: 80.0, minutes: 10.0 }).unwrap();
    let mut seen = vec![];
    for minute in 1..=15 {
        let surprise = if (3..=6).contains(&minute) { source } else { 0.0 };
        let power = oven.read(|o| o.power.0);
        now.speed = GAIN * power + surprise - 0.06 * (now.temperature - 20.0);
        now.temperature += now.speed;
        let state = measured(&oven, now).unwrap();
        println!("  minute {minute:2}: {:.1} degrees, {state:.0?}", now.temperature);
        let done = state == Now::Done;
        seen.push(state);
        if done {
            assert_eq!(measured(&oven, now).unwrap(), Now::NoOrder);
            break;
        }
    }
    seen
}

fn main() {
    let order = Order { goal: 80.0, minutes: 5.0 };
    // The order was decided at 60 degrees, with a rise of 1 degree per minute. Then, before it is applied:
    let cases = [
        ("nothing new", 60.0, 1.0, Ok(Kept { value: 45.0, plan: 0 })),
        ("a weak source", 62.0, 2.4, Ok(Kept { value: 30.0, plan: 0 })),
        ("a strong source", 64.0, 5.0, Err(Refused::Useless)),
        ("a door left open", 40.0, -2.0, Ok(Kept { value: 100.0, plan: 1 })),
    ];
    for (surprise, temperature, speed, expected) in cases {
        let start = Measure { temperature: 60.0, speed: 1.0 };
        let oven = Store::new(Oven { measure: start.into(), power: Power(20.0).into(), order: None.into() }).unwrap();
        oven.atomic(|o| {
            *o.measure = Measure { temperature, speed };
            Ok::<_, Broken>(())
        })
        .unwrap();
        let result = heat(&oven, &order).map(|k| Kept { value: k.value.round(), ..k });
        println!("{surprise:17} {temperature} degrees, {speed:+} per minute: {result:?}");
        assert_eq!(result, expected);
        // Refused: the power has not moved.
        if result.is_err() {
            oven.read(|o| assert_eq!(*o.power, Power(20.0)));
        }
    }

    println!("a weak source on the way:");
    let seen = surprise_on_the_way(1.0);
    assert!(!seen.contains(&Now::Pause) && seen.contains(&Now::Done));

    println!("a strong source on the way:");
    let seen = surprise_on_the_way(5.0);
    let pause = seen.iter().position(|n| *n == Now::Pause).unwrap();
    assert!(seen[pause..].iter().any(|n| matches!(n, Now::Heat(_))), "starts again after the source");
    assert_eq!(seen.last(), Some(&Now::Done));
}
