//! The promises of the crate, one by one, then against a simple model.
#![allow(clippy::type_complexity)]
use evamant::{state, Broken, Map, Rule, SortedMap, Store, Table, Value};
use std::collections::{BTreeMap, HashMap};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicU32, Ordering::SeqCst},
    Arc,
};

/// Between 0 and 99.
#[derive(Clone, Debug, PartialEq)]
struct Small(i64);
impl Rule for Small {
    fn check(&self) -> Result<(), &'static str> {
        if (0..100).contains(&self.0) {
            Ok(())
        } else {
            Err("small")
        }
    }
}

state! {
    #[derive(Debug, PartialEq, Clone)]
    struct Inner as InnerTx { list: Table<Small> }
}
impl Rule for Inner {}
state! {
    #[derive(Debug, PartialEq, Clone)]
    struct All as AllTx {
        table: Table<Small>,
        map: Map<String, Small>,
        value: Value<Small>,
        inner: Inner,
    }
}
impl Rule for All {
    fn check(&self) -> Result<(), &'static str> {
        if self.table.len() <= 30 {
            Ok(())
        } else {
            Err("not too long")
        }
    }
}

fn all() -> All {
    All {
        table: (0..5).map(Small).collect(),
        map: [("a", 1), ("b", 2)].map(|(k, v)| (k.to_string(), Small(v))).into_iter().collect(),
        value: Value::new(Small(7)),
        inner: Inner { list: Table::from(vec![Small(1)]) },
    }
}
fn change_everything(s: &mut AllTx) {
    s.table[1].0 = 50;
    s.table.push(Small(6));
    s.table.swap_remove(0);
    s.table.pop();
    s.map.insert("c".into(), Small(3));
    s.map.remove("a");
    s.map.get_mut("b").unwrap().0 = 20;
    s.value.0 += 1;
    s.inner.list[0].0 = 2;
}

#[derive(Debug, PartialEq)]
enum Error {
    Mine(usize),
    Rule(Broken),
}
impl From<Broken> for Error {
    fn from(b: Broken) -> Self {
        Error::Rule(b)
    }
}

#[test]
fn an_error_undoes_everything() {
    let s = Store::new(all()).unwrap();
    assert_eq!(
        s.atomic(|s| {
            change_everything(s);
            Err::<(), _>(Error::Mine(0))
        }),
        Err(Error::Mine(0))
    );
    assert_eq!(s.into_inner(), all());
}

#[test]
fn a_panic_undoes_everything_and_the_store_still_works() {
    let s = Store::new(all()).unwrap();
    let r = catch_unwind(AssertUnwindSafe(|| {
        s.atomic(|s| -> Result<(), Broken> {
            change_everything(s);
            resume_unwind(Box::new("silent"))
        })
    }));
    assert!(r.is_err());
    s.read(|s| assert_eq!(*s, all()));
    s.atomic(|s| {
        change_everything(s);
        Ok::<_, Broken>(())
    })
    .unwrap();
    s.read(|s| assert_eq!((s.value.0, s.map.len(), s.inner.list[0].0), (8, 2, 2)));
}

/// Each way of breaking a rule, in each place.
#[test]
fn broken_rules_undo_everything() {
    let changes: [(&str, fn(&mut AllTx)); 10] = [
        ("small", |s| s.table[2].0 = -1),
        ("small", |s| {
            s.table.push(Small(100));
        }),
        ("small", |s| s.map.get_mut("a").unwrap().0 = 100),
        ("small", |s| {
            s.map.insert("z".into(), Small(-5));
        }),
        ("small", |s| s.value.0 = 1000),
        ("small", |s| s.inner.list[0].0 = -1),
        // changed, then moved by a removal, once or twice
        ("small", |s| {
            s.table[4].0 = -1;
            s.table.swap_remove(0);
        }),
        ("small", |s| {
            s.table[4].0 = -1;
            s.table.swap_remove(2);
            s.table.pop();
            s.table.swap_remove(0);
        }),
        // a wrong row hidden behind later right ones
        ("small", |s| {
            s.table[0].0 = -1;
            s.table[1].0 = 1;
            s.table[0].0 -= 1;
            s.table[1].0 = 2;
        }),
        ("not too long", |s| {
            for _ in 0..40 {
                s.table.push(Small(1));
            }
        }),
    ];
    for (n, (rule, change)) in changes.into_iter().enumerate() {
        let s = Store::new(all()).unwrap();
        let r = s.atomic(|s| {
            change_everything(s);
            s.table.push(Small(0));
            s.map.insert("a".into(), Small(0));
            change(s);
            Ok(())
        });
        assert_eq!(r.map_err(|b: Broken| b.rule()), Err(rule), "change {n}");
        assert_eq!(s.into_inner(), all(), "change {n}");
    }
}

#[test]
fn a_rule_may_be_broken_for_a_moment() {
    let s = Store::new(all()).unwrap();
    s.atomic(|s| {
        s.table[0].0 = -5;
        s.table[0].0 += 10;
        s.table.push(Small(-1));
        s.table.pop();
        Ok::<_, Broken>(())
    })
    .unwrap();
    s.read(|s| assert_eq!(s.table[0], Small(5)));
}

#[test]
fn a_store_starts_right() {
    let mut a = all();
    a.map = [("bad".to_string(), Small(-1))].into_iter().collect();
    assert_eq!(Store::new(a).unwrap_err().to_string(), "rule broken: small, in map[\"bad\"]");
    // every row is right, but the state as a whole is not
    let mut a = all();
    a.table = vec![Small(1); 31].into();
    assert_eq!(Store::new(a).unwrap_err().rule(), "not too long");
}

#[test]
fn actions_wait_for_the_commit() {
    let s = Arc::new(Store::new(all()).unwrap());
    let done = Arc::new(AtomicU32::new(0));
    let action = |inside: bool| {
        let (done, s) = (done.clone(), s.clone());
        // The lock is released: the store can be used.
        move || {
            done.fetch_add(if inside { s.read(|s| s.value.0 as u32) } else { 100 }, SeqCst);
        }
    };
    let _ = s.atomic(|t| {
        t.on_commit(action(false));
        Err::<(), _>(Error::Mine(0))
    });
    let _ = s.atomic(|t| {
        t.on_commit(action(false));
        t.value.0 = -1;
        Ok::<_, Broken>(())
    });
    let _ = catch_unwind(AssertUnwindSafe(|| {
        s.atomic(|t| -> Result<(), Broken> {
            t.on_commit(action(false));
            resume_unwind(Box::new("silent"))
        })
    }));
    assert_eq!(done.load(SeqCst), 0);
    s.atomic(|t| {
        t.on_commit(action(true));
        t.value.0 = 42;
        Ok::<_, Broken>(())
    })
    .unwrap();
    assert_eq!(done.load(SeqCst), 42);
}

#[test]
fn using_a_store_inside_itself_panics_instead_of_waiting_forever() {
    let (s, other) = (Store::new(all()).unwrap(), Store::new(all()).unwrap());
    for inner in [
        |s: &Store<All>| s.read(|_| ()),
        |s: &Store<All>| {
            let _ = s.atomic(|_| Ok::<_, Broken>(()));
        },
    ] {
        let r = catch_unwind(AssertUnwindSafe(|| {
            s.atomic(|t| {
                t.value.0 = 9;
                inner(&s);
                Ok::<_, Broken>(())
            })
        }));
        assert!(r.unwrap_err().downcast_ref::<&str>().unwrap().contains("inside its own"));
        s.read(|s| assert_eq!(*s, all()));
        // Another store is fine.
        s.atomic(|_| {
            inner(&other);
            Ok::<_, Broken>(())
        })
        .unwrap();
    }
}

/// Handles of two stores swapped by a twisted program: each table still undoes its own changes.
#[test]
fn swapped_handles_change_nothing_to_the_promise() {
    let (a, b) = (Store::new(all()).unwrap(), Store::new(all()).unwrap());
    let r = a.atomic(|ta| {
        b.atomic(|tb| {
            std::mem::swap(&mut ta.table[0], &mut tb.table[1]);
            tb.value.0 = 1;
            Ok::<_, Error>(())
        })?;
        Err::<(), _>(Error::Mine(0))
    });
    assert_eq!(r, Err(Error::Mine(0)));
    assert_eq!(a.into_inner(), all());
    b.read(|b| assert_eq!((b.table[1].clone(), b.value.0), (Small(0), 1)));
}

/// 60,000 random changes, compared with a copy of the whole state.
#[test]
fn random_changes_against_a_model() {
    let mut x = 0x9E3779B97F4A7C15u64;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 20) as usize % n
    };
    let s = Store::new(all()).unwrap();
    let mut table: Vec<i64> = (0..5).collect();
    let mut map: HashMap<String, i64> = [("a".into(), 1), ("b".into(), 2)].into();
    let (mut kept, mut undone) = (0, 0);
    for _ in 0..60_000 {
        let (mut t2, mut m2) = (table.clone(), map.clone());
        let fail = rnd(5) == 0;
        let r = s.atomic(|s| {
            for _ in 0..rnd(9) {
                let v = if rnd(25) == 0 { 100 } else { rnd(100) as i64 };
                let key = ["a", "b", "c", "d", "e"][rnd(5)];
                match rnd(8) {
                    0 | 1 if !t2.is_empty() => {
                        let i = rnd(t2.len());
                        s.table[i].0 = v;
                        t2[i] = v;
                    }
                    2 => {
                        assert_eq!(s.table.push(Small(v)), t2.len());
                        t2.push(v);
                    }
                    3 => assert_eq!(s.table.pop().map(|r| r.0), t2.pop()),
                    4 if !t2.is_empty() => {
                        let i = rnd(t2.len());
                        assert_eq!(s.table.swap_remove(i).0, t2.swap_remove(i));
                    }
                    5 => assert_eq!(s.map.insert(key.into(), Small(v)).map(|r| r.0), m2.insert(key.into(), v)),
                    6 => assert_eq!(s.map.remove(key).map(|r| r.0), m2.remove(key)),
                    7 => {
                        let (a, b) = (s.map.get_mut(key), m2.get_mut(key));
                        assert_eq!(a.is_some(), b.is_some());
                        if let (Some(a), Some(b)) = (a, b) {
                            a.0 = v;
                            *b = v;
                        }
                    }
                    _ => {}
                }
            }
            if fail {
                Err(Error::Mine(0))
            } else {
                Ok(())
            }
        });
        let right = t2.iter().chain(m2.values()).all(|v| (0..100).contains(v)) && t2.len() <= 30;
        assert_eq!(r.is_ok(), right && !fail);
        if r.is_ok() {
            (table, map) = (t2, m2);
            kept += 1;
        } else {
            undone += 1;
        }
        s.read(|s| {
            assert!(s.table.iter().map(|r| r.0).eq(table.iter().copied()));
            assert_eq!(s.map.iter().map(|(k, v)| (k.clone(), v.0)).collect::<HashMap<_, _>>(), map);
        });
    }
    assert!(kept > 10_000 && undone > 10_000, "weak test: {kept} {undone}");
}

#[test]
fn threads_never_see_a_change_in_progress() {
    let s = Store::new(all()).unwrap();
    let sum = |s: &All| s.table.iter().chain(s.map.iter().map(|(_, v)| v)).map(|r| r.0).sum::<i64>();
    let total = s.read(sum);
    std::thread::scope(|scope| {
        for t in 0..4usize {
            let s = &s;
            scope.spawn(move || {
                for n in 0..5000 {
                    let i = (n * 7 + t) % 5;
                    let _ = s.atomic(|s| {
                        s.table[i].0 -= 3;
                        if n % 11 == 0 {
                            return Err(Error::Mine(0));
                        }
                        s.map.get_mut(["a", "b"][n % 2]).unwrap().0 += 3;
                        Ok(())
                    });
                    let _ = s.atomic(|s| {
                        s.map.get_mut(["a", "b"][n % 2]).unwrap().0 -= 3;
                        s.table[i].0 += 3;
                        Ok::<_, Broken>(())
                    });
                    assert_eq!(s.read(sum), total);
                }
            });
        }
    });
    assert_eq!(s.read(sum), total);
}

state! {
    struct Ordered as OrderedTx { rows: SortedMap<u8, Small> }
}
impl Rule for Ordered {}

/// 60,000 random changes to a sorted map, compared with a copy of all of it.
#[test]
fn random_changes_to_a_sorted_map() {
    let mut x = 0x2545F4914F6CDD1Du64;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 20) as usize % n
    };
    let s = Store::new(Ordered { rows: SortedMap::new() }).unwrap();
    let (mut model, mut kept, mut undone) = (BTreeMap::<u8, i64>::new(), 0, 0);
    for _ in 0..60_000 {
        let (mut m, fail) = (model.clone(), rnd(5) == 0);
        let r = s.atomic(|s| {
            for _ in 0..rnd(9) {
                let (k, v) = (rnd(12) as u8, if rnd(25) == 0 { 100 } else { rnd(100) as i64 });
                match rnd(5) {
                    0 | 1 => assert_eq!(s.rows.insert(k, Small(v)).map(|r| r.0), m.insert(k, v)),
                    2 => assert_eq!(s.rows.remove(&k).map(|r| r.0), m.remove(&k)),
                    3 => assert_eq!(s.rows.first().map(|(k, r)| (*k, r.0)), m.first_key_value().map(|(k, v)| (*k, *v))),
                    _ => {
                        let (a, b) = (s.rows.get_mut(&k), m.get_mut(&k));
                        assert_eq!(a.is_some(), b.is_some());
                        if let (Some(a), Some(b)) = (a, b) {
                            a.0 = v;
                            *b = v;
                        }
                    }
                }
            }
            if fail {
                Err(Error::Mine(0))
            } else {
                Ok(())
            }
        });
        assert_eq!(r.is_ok(), !fail && m.values().all(|v| (0..100).contains(v)));
        if r.is_ok() {
            model = m;
            kept += 1;
        } else {
            undone += 1;
        }
        s.read(|s| assert!(s.rows.iter().map(|(k, r)| (*k, r.0)).eq(model.iter().map(|(k, v)| (*k, *v)))));
    }
    assert!(kept > 10_000 && undone > 10_000, "weak test: {kept} {undone}");
}

/// What a chain of plans keeps, and what each plan saw on its way.
#[test]
fn plans_are_tried_in_order_from_the_same_state() {
    use std::sync::Mutex;
    let sent = Arc::new(Mutex::new(vec![]));
    // Bit n: plan n is accepted.
    for accepted in 0..8 {
        for by_rule in [false, true] {
            let store = Store::new(all()).unwrap();
            let tried = Mutex::new(vec![]);
            let step = |s: &mut AllTx, n: usize| {
                tried.lock().unwrap().push(n);
                assert_eq!((s.table.len(), s.table[1].0, s.map.len(), s.value.0), (5, 1, 2, 7), "starts clean");
                assert_eq!((s.inner.list.len(), s.inner.list[0].0), (1, 1), "starts clean");
                change_everything(s);
                s.value.0 = 10 + n as i64;
                let sent = sent.clone();
                s.on_commit(move || sent.lock().unwrap().push(n));
                match (accepted >> n & 1 == 1, by_rule) {
                    (true, _) => Ok(n),
                    (false, true) => {
                        s.value.0 = 100;
                        Ok(n)
                    }
                    (false, false) => Err(Error::Mine(n)),
                }
            };
            let same = |e: Error, n: usize| match e {
                Error::Mine(m) => assert!(!by_rule && m == n),
                Error::Rule(b) => assert!(by_rule && b.rule() == "small"),
            };
            let result = store
                .plan(|s| step(s, 0))
                .or(|s, e| {
                    same(e, 0);
                    step(s, 1)
                })
                .or(|s, e| {
                    same(e, 1);
                    step(s, 2)
                })
                .run();
            let sent = std::mem::take(&mut *sent.lock().unwrap());
            match (0..3).find(|n| accepted >> n & 1 == 1) {
                Some(n) => {
                    let kept = result.unwrap_or_else(|_| panic!("plan {n} is right"));
                    assert_eq!((kept.plan, kept.value), (n, n));
                    assert_eq!(*tried.lock().unwrap(), (0..=n).collect::<Vec<_>>());
                    assert_eq!(sent, [n], "only the message of the plan that is kept");
                    let expected = Store::new(all()).unwrap();
                    expected
                        .atomic(|s| {
                            change_everything(s);
                            s.value.0 = 10 + n as i64;
                            Ok::<_, Broken>(())
                        })
                        .unwrap();
                    assert_eq!(store.into_inner(), expected.into_inner());
                }
                None => {
                    same(result.expect_err("no plan is right"), 2);
                    assert_eq!(sent, []);
                    assert_eq!(store.into_inner(), all());
                }
            }
        }
    }
}

#[test]
fn a_panic_is_not_a_refusal() {
    for wrong in 0..2 {
        let store = Store::new(all()).unwrap();
        let mut last = false;
        let r = catch_unwind(AssertUnwindSafe(|| {
            store
                .plan(|s| {
                    change_everything(s);
                    assert!(wrong != 0, "bug");
                    Err::<(), _>(Error::Mine(0))
                })
                .or(|s, _| {
                    change_everything(s);
                    panic!("bug")
                })
                .or(|_, _| {
                    last = true;
                    Ok(())
                })
                .run()
        }));
        assert!(r.is_err() && !last);
        store.atomic(|_| Ok::<_, Broken>(())).unwrap();
        assert_eq!(store.into_inner(), all());
    }
}

/// Between a plan and its fallback, no other thread acts.
#[test]
fn nobody_comes_between_two_plans() {
    let store = Store::new(all()).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..2_000 {
                    let seen = std::cell::Cell::new(0);
                    store
                        .plan(|s| {
                            seen.set(s.value.0);
                            s.value.0 = 100;
                            std::thread::yield_now();
                            Ok::<_, Broken>(())
                        })
                        .or(|s, _| {
                            assert_eq!(s.value.0, seen.get());
                            s.value.0 = (s.value.0 + 1) % 100;
                            Ok(())
                        })
                        .run()
                        .unwrap();
                }
            });
        }
    });
    assert_eq!(store.into_inner().value.0, (7 + 8_000) % 100);
}

#[test]
fn a_plan_does_nothing_before_it_runs_and_never_waits_for_itself() {
    let store = Store::new(all()).unwrap();
    let mut called = false;
    drop(store.plan(|_| {
        called = true;
        Ok::<_, Broken>(())
    }));
    assert!(!called);
    let inside = || store.plan(|_| Ok::<_, Broken>(())).run().is_ok();
    let r = catch_unwind(AssertUnwindSafe(|| store.plan(|_| Ok::<_, Broken>(inside())).run().is_ok()));
    assert!(r.is_err());
    assert!(inside());
}
