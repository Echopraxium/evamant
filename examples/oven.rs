//! An oven, and an order that a surprise makes useless: someone asks for more heat, but another source
//! of heat gets there first.
//!
//! An order says what it wants (a temperature, and when), not what to do (30 % more power). So it can be
//! judged again at the moment it is applied, on the latest measure.
//!
//! cargo run --example oven
use evamant::{state, Broken, Rule, Store, Value};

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
    struct Oven as OvenTx { measure: Value<Measure>, power: Value<Power> }
}
impl Rule for Oven {}

/// "Be at `goal` degrees in `minutes`."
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

/// Raises the power by what is missing, no more. Returns the new power.
fn heat(oven: &Store<Oven>, order: &Order) -> Result<f64, Refused> {
    oven.atomic(|o| {
        // No measure can arrive between this forecast and the change of power.
        let forecast = o.measure.temperature + o.measure.speed * order.minutes;
        let missing = order.goal - forecast;
        if missing <= 0.0 {
            return Err(Refused::Useless);
        }
        o.power.0 += missing / order.minutes / GAIN;
        Ok(o.power.0)
    })
}

fn main() {
    let order = Order { goal: 80.0, minutes: 5.0 };
    // The order was decided at 60 degrees, with a rise of 1 degree per minute. Then, before it is applied:
    let cases = [
        ("nothing new", 60.0, 1.0, Ok(45.0)),
        ("a weak source", 62.0, 2.4, Ok(30.0)),
        ("a strong source", 64.0, 5.0, Err(Refused::Useless)),
        ("a door left open", 40.0, -2.0, Err(Refused::Rule("power between -100 and 100 %"))),
    ];
    for (surprise, temperature, speed, expected) in cases {
        let start = Measure { temperature: 60.0, speed: 1.0 };
        let oven = Store::new(Oven { measure: start.into(), power: Power(20.0).into() }).unwrap();
        oven.atomic(|o| {
            *o.measure = Measure { temperature, speed };
            Ok::<_, Broken>(())
        })
        .unwrap();
        let result = heat(&oven, &order).map(|p| p.round());
        println!("{surprise:17} {temperature} degrees, {speed:+} per minute: {result:?}");
        assert_eq!(result, expected);
        // Refused: the power has not moved.
        if result.is_err() {
            oven.read(|o| assert_eq!(*o.power, Power(20.0)));
        }
    }
}
