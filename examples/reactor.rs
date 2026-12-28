//! A toy nuclear plant: pumps that break, operators who want to stop others, power orders, and an
//! emergency stop. The physics is much simplified; it is a program to try the crate on, not a model to
//! trust.
//!
//! Two worlds are kept apart. `Core` is nature: it obeys nobody. `Plant` is what the control room knows
//! and decides. The rules are about decisions; when a fact would break one (a pump breaks), the fact is
//! kept and the decision changes, in one step.
//!
//! cargo run --release --example reactor
use evamant::{state, Broken, Kept, Rule, Store, Table, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// A group of control rods, in % out of the core. The more they are out, the more power.
#[derive(Clone, Copy, Debug)]
struct Rods(f64);
impl Rule for Rods {
    fn check(&self) -> Result<(), &'static str> {
        if (0.0..=100.0).contains(&self.0) {
            Ok(())
        } else {
            Err("rods between 0 and 100 %")
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pump {
    Running,
    /// Stopped by someone.
    Stopped,
    Broken,
}
impl Rule for Pump {}

/// What the sensors say. No rule: see `examples/oven.rs`.
#[derive(Clone, Copy, Debug)]
struct Sensors {
    /// % of full power, from the chain reaction.
    power: f64,
    /// Degrees.
    water: f64,
}
impl Rule for Sensors {}

state! {
    struct Plant as PlantTx {
        sensors: Value<Sensors>,
        rods: Table<Rods>,
        pumps: Table<Pump>,
        /// The power we want, in %.
        order: Value<f64>,
        /// The emergency stop.
        stopped: Value<bool>,
        /// Cold water from a tank, without pumps.
        backup: Value<bool>,
    }
}

fn running(pumps: &Table<Pump>) -> usize {
    pumps.iter().filter(|p| **p == Pump::Running).count()
}

impl Rule for Plant {
    fn check(&self) -> Result<(), &'static str> {
        let pumps = running(&self.pumps);
        if !(0.0..=100.0).contains(&*self.order) {
            return Err("order between 0 and 100 %");
        }
        if *self.stopped {
            if *self.order != 0.0 || self.rods.iter().any(|r| r.0 != 0.0) {
                return Err("all rods in after an emergency stop");
            }
            // The reaction has stopped, not the heat of what it left behind.
            if pumps == 0 && !*self.backup {
                return Err("always something to cool the core");
            }
        } else if pumps < if *self.order > 50.0 { 3 } else { 2 } {
            return Err("enough pumps for this power");
        }
        Ok(())
    }
    fn details(&self) -> Option<String> {
        let state = if *self.stopped { "stopped".into() } else { format!("order {} %", self.order.round()) };
        Some(format!("{} pumps running, {state}", running(&self.pumps)))
    }
}

/// A power station in balance at full power.
fn plant() -> Store<Plant> {
    Store::new(Plant {
        sensors: Sensors { power: 100.0, water: 305.0 }.into(),
        rods: vec![Rods(80.0); 4].into(),
        pumps: vec![Pump::Running; 4].into(),
        order: 100.0.into(),
        stopped: false.into(),
        backup: false.into(),
    })
    .unwrap()
}

fn emergency_stop(p: &mut PlantTx) {
    *p.stopped = true;
    *p.order = 0.0;
    p.rods.iter_mut().for_each(|r| r.0 = 0.0);
}

/// What was done about a broken pump, by number of plan.
const REACTIONS: [&str; 4] = ["go on", "down to 50 %", "emergency stop", "emergency stop, water from the backup tank"];

/// A pump has broken. That can't be refused, so the last plan is one that no rule can refuse.
fn breaks(plant: &Store<Plant>, pump: usize) -> Kept<()> {
    let broken = move |p: &mut PlantTx| p.pumps[pump] = Pump::Broken;
    plant
        .plan(move |p| {
            broken(p);
            Ok::<_, Broken>(())
        })
        .or(move |p, _| {
            broken(p);
            *p.order = p.order.min(50.0);
            Ok(())
        })
        .or(move |p, _| {
            broken(p);
            emergency_stop(p);
            Ok(())
        })
        .or(move |p, _| {
            broken(p);
            emergency_stop(p);
            *p.backup = true;
            Ok(())
        })
        .run()
        .expect("the last plan is always possible")
}

/// Stops or starts a pump that works. No check here: the rule of the plant does it.
fn switch(plant: &Store<Plant>, pump: usize, to: Pump) -> Result<(), Broken> {
    plant.atomic(|p| {
        if p.pumps[pump] != Pump::Broken {
            p.pumps[pump] = to;
        }
        Ok(())
    })
}

fn order(plant: &Store<Plant>, power: f64) -> Result<(), Broken> {
    plant.atomic(|p| {
        *p.order = power;
        Ok(())
    })
}

/// New measures. Too hot or too strong: emergency stop, before anybody can do anything else.
/// Otherwise the rods move a little towards the power we want. `slope`: % of power per second.
fn measured(plant: &Store<Plant>, sensors: Sensors, slope: f64) -> Result<(), Broken> {
    plant.atomic(|p| {
        *p.sensors = sensors;
        if *p.stopped {
            return Ok(());
        }
        if sensors.water > 335.0 || sensors.power > 115.0 {
            emergency_stop(p);
            return Ok(());
        }
        let step = (0.02 * (*p.order - sensors.power - 2.0 * slope)).clamp(-0.4, 0.4);
        p.rods.iter_mut().for_each(|r| r.0 = (r.0 + step).clamp(0.0, 100.0));
        Ok(())
    })
}

/// Nature. Full power is 1.
struct Core {
    power: f64,
    /// Atoms that will send their neutrons later. They are why a reactor can be driven at all.
    delayed: f64,
    /// Heat of the waste, 7 % of the power, that no rod can stop.
    waste: f64,
    fuel: f64,
    water: f64,
    /// Where the rods really are: they take time to move.
    rods: f64,
}

impl Core {
    fn new() -> Self {
        Core { power: 1.0, delayed: 1.0, waste: 0.07, fuel: 905.0, water: 305.0, rods: 80.0 }
    }
    /// One second goes by.
    fn second(&mut self, rods: f64, pumps: usize, backup: bool) {
        const DT: f64 = 0.02;
        const DELAYED: f64 = 0.0065;
        for _ in 0..50 {
            self.rods += (rods - self.rods).clamp(-50.0 * DT, 50.0 * DT);
            // Hotter fuel and hotter water slow the reaction down.
            let balance = 0.0008 * (self.rods - 80.0) - 2.5e-5 * (self.fuel - 905.0) - 3e-4 * (self.water - 305.0);
            self.power = self.delayed / (1.0 - (balance / DELAYED).min(0.8));
            self.delayed += 0.08 * (self.power - self.delayed) * DT;
            self.waste += (0.07 * self.power - self.waste) / 600.0 * DT;
            let flow = 0.075 * pumps as f64 + if backup { 0.03 } else { 0.0 } + 0.004;
            let to_water = self.fuel - self.water;
            self.fuel += (120.0 * (0.93 * self.power + self.waste) - 0.2 * to_water) * DT;
            self.water += (0.01 * to_water - flow * (self.water - 285.0)) * DT;
        }
    }
}

/// One second for the plant and its core.
fn second(plant: &Store<Plant>, core: &mut Core) -> Result<(), Broken> {
    let before = core.power;
    let (rods, pumps, backup) =
        plant.read(|p| (p.rods.iter().map(|r| r.0).sum::<f64>() / p.rods.len() as f64, running(&p.pumps), *p.backup));
    core.second(rods, pumps, backup);
    let sensors = Sensors { power: core.power * 100.0, water: core.water };
    measured(plant, sensors, (core.power - before) * 100.0)
}

/// A bad day, always the same.
fn a_bad_day() {
    let (plant, mut core) = (plant(), Core::new());
    let mut hottest: f64 = 0.0;
    for t in 0..=1200 {
        let event = match t {
            60 => Some(("pump 0 breaks", REACTIONS[breaks(&plant, 0).plan].to_string())),
            120 => Some(("stop pump 1 to grease it", said(switch(&plant, 1, Pump::Stopped)))),
            180 => Some(("pump 1 breaks", REACTIONS[breaks(&plant, 1).plan].to_string())),
            420 => Some(("order: 100 %", said(order(&plant, 100.0)))),
            480 => Some(("pump 2 breaks", REACTIONS[breaks(&plant, 2).plan].to_string())),
            540 => Some(("order: 30 %", said(order(&plant, 30.0)))),
            600 => Some(("pump 3 breaks", REACTIONS[breaks(&plant, 3).plan].to_string())),
            _ => None,
        };
        if let Some((what, answer)) = event {
            println!("{t:5} s  {what}: {answer}");
        } else if t % 60 == 30 && !(700..=1140).contains(&t) {
            println!(
                "{t:5} s      power {:5.1} %, heat {:5.1} %, water {:.0} degrees",
                core.power * 100.0,
                (0.93 * core.power + core.waste) * 100.0,
                core.water
            );
        }
        second(&plant, &mut core).unwrap();
        hottest = hottest.max(core.water);
        // The power follows the order, and the rods don't shake.
        if [59, 179, 479].contains(&t) {
            plant.read(|p| {
                assert!((p.sensors.power - *p.order).abs() < 1.0);
                assert!((p.rods[0].0 - core.rods).abs() < 0.05);
            });
        }
    }
    println!("hottest water: {hottest:.0} degrees (it boils at 345)");
    assert!(hottest < 345.0);
}

fn said(r: Result<(), Broken>) -> String {
    match r {
        Ok(()) => "done".into(),
        Err(b) => format!("refused, {b}"),
    }
}

/// Everybody at once: the core, four operators who stop and start pumps, and one who orders power.
/// Each operator only thinks of one pump; none of them checks what the others do.
fn everybody_at_once() {
    let (plant, over) = (plant(), AtomicBool::new(false));
    let (done, refused, seen) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let count = |r: Result<(), Broken>| if r.is_ok() { &done } else { &refused }.fetch_add(1, Relaxed);
    std::thread::scope(|s| {
        let (plant, over, count, seen) = (&plant, &over, &count, &seen);
        for pump in 0..4 {
            s.spawn(move || {
                while !over.load(Relaxed) {
                    count(switch(plant, pump, Pump::Stopped));
                    std::thread::yield_now();
                    count(switch(plant, pump, Pump::Running));
                }
            });
        }
        s.spawn(move || {
            for n in (0u64..).take_while(|_| !over.load(Relaxed)) {
                count(order(plant, (n * 37 % 101) as f64));
            }
        });
        s.spawn(move || {
            while !over.load(Relaxed) {
                plant.read(|p| {
                    let need = if *p.order > 50.0 { 3 } else { 2 };
                    assert!(*p.stopped || running(&p.pumps) >= need);
                });
                seen.fetch_add(1, Relaxed);
            }
        });
        let mut core = Core::new();
        let result = (0..20_000).try_for_each(|_| second(plant, &mut core));
        over.store(true, Relaxed);
        result.unwrap();
    });
    assert!(plant.read(|p| !*p.stopped), "the plant has worked all along");
    println!(
        "everybody at once: {} orders done, {} refused, never too few pumps in {} looks",
        done.load(Relaxed),
        refused.load(Relaxed),
        seen.load(Relaxed)
    );
}

fn main() {
    a_bad_day();
    everybody_at_once();
}
