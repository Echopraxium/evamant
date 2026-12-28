//! Each small function, one by one. Written with cargo-mutants, which found them untested.
use evamant::{state, Broken, Map, Rule, SortedMap, Store, Table, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Even(i32);
impl Rule for Even {
    fn check(&self) -> Result<(), &'static str> {
        if self.0 % 2 == 0 {
            Ok(())
        } else {
            Err("even")
        }
    }
}
state! {
    #[derive(Debug)]
    struct S as STx { table: Table<Even>, map: Map<String, Even>, value: Value<Even> }
}
impl Rule for S {}

state! {
    #[derive(Debug)]
    struct O as OTx { rows: SortedMap<String, Even> }
}
impl Rule for O {}

fn sorted(rows: &[(&str, i32)]) -> SortedMap<String, Even> {
    rows.iter().map(|(k, v)| (k.to_string(), Even(*v))).collect()
}
fn map(rows: &[(&str, i32)]) -> Map<String, Even> {
    rows.iter().map(|(k, v)| (k.to_string(), Even(*v))).collect()
}
fn table(rows: &[i32]) -> Table<Even> {
    rows.iter().copied().map(Even).collect()
}

#[test]
fn a_store_refuses_a_wrong_start_wherever_it_is() {
    let try_new = |t: &[i32], m: i32, v: i32| {
        Store::new(S { table: table(t), map: map(&[("k", m)]), value: Even(v).into() }).map(|_| ())
    };
    assert_eq!(try_new(&[2, 4], 6, 8), Ok(()));
    for r in [try_new(&[2, 3], 6, 8), try_new(&[2, 4], 7, 8), try_new(&[2, 4], 6, 9)] {
        assert_eq!(r.unwrap_err().rule(), "even");
    }
}

#[test]
fn reading_a_table() {
    let (empty, t) = (Table::<Even>::new(), table(&[2, 4, 6]));
    assert!(empty.is_empty() && !t.is_empty());
    assert_eq!((empty.len(), t.len()), (0, 3));
    assert_eq!((t.get(1), t.get(3), t[2]), (Some(&Even(4)), None, Even(6)));
    assert_eq!(t.as_slice(), [Even(2), Even(4), Even(6)]);
    assert_eq!((&t).into_iter().map(|r| r.0).sum::<i32>(), 12);
    assert_eq!(format!("{t:?}"), "[Even(2), Even(4), Even(6)]");
    assert!(t == table(&[2, 4, 6]) && t != table(&[2, 4]) && t != table(&[2, 4, 8]) && empty == Table::default());
    assert_eq!(Vec::from(t), [Even(2), Even(4), Even(6)]);
}

#[test]
fn reading_a_map() {
    let (empty, m) = (Map::<String, Even>::new(), map(&[("a", 2), ("b", 4)]));
    assert!(empty.is_empty() && !m.is_empty());
    assert_eq!((empty.len(), m.len()), (0, 2));
    assert_eq!((m.get("a"), m.get("z"), m["b"]), (Some(&Even(2)), None, Even(4)));
    assert!(m.contains_key("a") && !m.contains_key("z"));
    assert_eq!((&m).into_iter().map(|(k, v)| k.len() as i32 + v.0).sum::<i32>(), 8);
    assert_eq!(format!("{:?}", map(&[("a", 2)])), r#"{"a": Even(2)}"#);
    assert!(
        m == map(&[("b", 4), ("a", 2)])
            && m != map(&[("a", 2)])
            && m != map(&[("a", 2), ("b", 6)])
            && empty == Map::default()
    );
    assert_eq!(HashMap::from(m), HashMap::from([("a".to_string(), Even(2)), ("b".to_string(), Even(4))]));
}

#[test]
fn reading_a_sorted_map() {
    let (empty, m) = (SortedMap::<String, Even>::new(), sorted(&[("a", 2), ("b", 4)]));
    assert!(empty.is_empty() && !m.is_empty());
    assert_eq!((empty.len(), m.len()), (0, 2));
    assert_eq!((m.get("a"), m.get("z"), m["b"]), (Some(&Even(2)), None, Even(4)));
    assert!(m.contains_key("a") && !m.contains_key("z"));
    assert_eq!((&m).into_iter().map(|(k, v)| k.len() as i32 + v.0).sum::<i32>(), 8);
    assert_eq!(format!("{:?}", sorted(&[("a", 2)])), r#"{"a": Even(2)}"#);
    assert!(
        m == sorted(&[("b", 4), ("a", 2)])
            && m != sorted(&[("a", 2)])
            && m != sorted(&[("a", 2), ("b", 6)])
            && empty == SortedMap::default()
    );
    assert_eq!(BTreeMap::from(m), BTreeMap::from([("a".to_string(), Even(2)), ("b".to_string(), Even(4))]));
}

#[test]
fn a_sorted_map_is_in_order() {
    let m = sorted(&[("d", 8), ("a", 2), ("c", 6), ("b", 4)]);
    let keys = |r: std::collections::btree_map::Range<'_, String, Even>| r.map(|(k, _)| k.as_str()).collect::<String>();
    assert_eq!(m.iter().map(|(k, _)| k.as_str()).collect::<String>(), "abcd");
    assert_eq!((m.first().unwrap().1, m.last().unwrap().1), (&Even(2), &Even(8)));
    assert_eq!(
        (keys(m.range("b".to_string()..)), keys(m.range("b".to_string().."d".to_string()))),
        ("bcd".into(), "bc".into())
    );
    assert!(SortedMap::<String, Even>::new().first().is_none());
    let s = Store::new(O { rows: m }).unwrap();
    s.atomic(|s| {
        assert_eq!((s.rows.first().unwrap().1, s.rows.last().unwrap().1), (&Even(2), &Even(8)));
        s.rows.remove("a");
        s.rows.insert("e".into(), Even(10));
        assert_eq!((s.rows.first().unwrap().1, s.rows.last().unwrap().1), (&Even(4), &Even(10)));
        assert_eq!(keys(s.rows.range("c".to_string()..)), "cde");
        Ok::<_, Broken>(())
    })
    .unwrap();
}

#[test]
fn a_sorted_map_in_the_middle_of_a_change() {
    let s = Store::new(O { rows: sorted(&[]) }).unwrap();
    s.atomic(|s| {
        assert!(s.rows.is_empty() && s.rows.first().is_none() && s.rows.last().is_none());
        s.rows.insert("a".into(), Even(2));
        s.rows.insert("b".into(), Even(4));
        assert!(!s.rows.is_empty() && s.rows.len() == 2);
        assert_eq!((s.rows.get("a"), s.rows.get("z")), (Some(&Even(2)), None));
        assert!(s.rows.contains_key("a") && !s.rows.contains_key("z") && s.rows.get_mut("z").is_none());
        assert_eq!(s.rows.iter().map(|(_, r)| r.0).sum::<i32>(), 6);
        Ok::<_, Broken>(())
    })
    .unwrap();
    assert_eq!(Store::new(O { rows: sorted(&[("a", 1)]) }).unwrap_err().rule(), "even");
}

#[test]
fn reading_a_value() {
    let v = Value::new(Even(2));
    assert!(v == Value::from(Even(2)) && v != Value::new(Even(4)));
    assert_eq!((format!("{v:?}"), v.0, v.into_inner()), ("Even(2)".into(), 2, Even(2)));
}

#[test]
fn reading_in_the_middle_of_a_change() {
    let s = Store::new(S { table: table(&[]), map: map(&[]), value: Value::default() }).unwrap();
    s.atomic(|s| {
        assert!(s.table.is_empty() && s.map.is_empty());
        assert_eq!((s.table.len(), s.map.len()), (0, 0));
        assert_eq!((s.table.push(Even(2)), s.table.push(Even(4))), (0, 1));
        s.map.insert("a".into(), Even(6));
        s.map.insert("b".into(), Even(8));
        assert!(!s.table.is_empty() && !s.map.is_empty());
        assert_eq!((s.table.len(), s.map.len()), (2, 2));
        assert_eq!((s.table.get(1), s.table.get(2), s.table[0]), (Some(&Even(4)), None, Even(2)));
        assert!(s.table.get_mut(2).is_none() && s.map.get_mut("z").is_none());
        assert_eq!((s.map.get("a"), s.map.get("z")), (Some(&Even(6)), None));
        assert!(s.map.contains_key("a") && !s.map.contains_key("z"));
        assert_eq!(s.table.iter().map(|r| r.0).sum::<i32>() + s.map.iter().map(|(_, r)| r.0).sum::<i32>(), 20);
        *s.value = Even(10);
        assert_eq!(*s.value, Even(10));
        Ok::<_, Broken>(())
    })
    .unwrap();
    assert!(format!("{s:?}").starts_with("Store(S { table: [Even(2), Even(4)]"));
}

#[test]
#[should_panic(expected = "no row 3 in a table of 1")]
fn changing_a_missing_row_panics() {
    let s = Store::new(S { table: table(&[2]), map: map(&[]), value: Value::default() }).unwrap();
    let _ = s.atomic(|s| {
        s.table[3] = Even(2);
        Ok::<_, Broken>(())
    });
}

/// The journal is emptied after each change: an old one is neither undone nor checked again.
#[test]
fn each_change_starts_afresh() {
    let s = Store::new(S { table: table(&[2]), map: map(&[("a", 2)]), value: Even(2).into() }).unwrap();
    s.atomic(|s| {
        s.table[0] = Even(4);
        s.map.insert("a".into(), Even(4));
        *s.value = Even(4);
        Ok::<_, Broken>(())
    })
    .unwrap();
    let r = s.atomic(|s| {
        s.table[0] = Even(6);
        s.map.remove("a");
        *s.value = Even(5);
        Ok::<_, Broken>(())
    });
    assert_eq!(r.unwrap_err().to_string(), "rule broken: even, in value");
    let s = s.into_inner();
    assert_eq!((s.table[0], s.map["a"], *s.value), (Even(4), Even(4), Even(4)));
}

#[test]
fn a_value_may_be_absent_but_not_wrong() {
    state! { struct Maybe as MaybeTx { value: Value<Option<Even>> } }
    impl Rule for Maybe {}
    let s = Store::new(Maybe { value: None.into() }).unwrap();
    let set = |v| {
        s.atomic(|s| {
            *s.value = v;
            Ok::<_, Broken>(())
        })
    };
    set(Some(Even(2))).unwrap();
    assert_eq!(set(Some(Even(3))).unwrap_err().rule(), "even");
    assert_eq!(s.read(|s| *s.value), Some(Even(2)));
    set(None).unwrap();
    assert_eq!(s.read(|s| *s.value), None);
}

#[test]
fn changing_every_row() {
    let s = Store::new(S { table: table(&[2, 4, 6]), map: map(&[]), value: Value::default() }).unwrap();
    let add = |by: [i32; 3]| {
        s.atomic(|s| {
            s.table[1].0 += 2; // a row already changed
            s.table.iter_mut().zip(by).for_each(|(row, by)| row.0 += by);
            Ok::<_, Broken>(())
        })
    };
    add([2, 0, 4]).unwrap();
    let rows = || s.read(|s| s.table.iter().map(|r| r.0).collect::<Vec<_>>());
    assert_eq!(rows(), [4, 6, 10]);
    // Every row is checked, and every row is undone.
    for wrong in 0..3 {
        let mut by = [2, 2, 2];
        by[wrong] = 1;
        assert_eq!(add(by).unwrap_err().rule(), "even");
        assert_eq!(rows(), [4, 6, 10]);
    }
}

/// A broken rule says where, however deep, and why, at the start and in a change.
#[test]
fn a_broken_rule_says_where_and_why() {
    #[derive(Clone)]
    struct Low(i32);
    impl Rule for Low {
        fn check(&self) -> Result<(), &'static str> {
            if self.0 < 10 {
                Ok(())
            } else {
                Err("low")
            }
        }
        fn details(&self) -> Option<String> {
            Some(format!("{} is not under 10", self.0))
        }
    }
    state! { struct Deep as DeepTx {
        table: Table<Low>, map: Map<char, Low>, sorted: SortedMap<(u8, u8), Low>, value: Value<Option<Low>>,
    } }
    impl Rule for Deep {
        fn check(&self) -> Result<(), &'static str> {
            if self.table.len() < 4 {
                Ok(())
            } else {
                Err("short")
            }
        }
        fn details(&self) -> Option<String> {
            Some(format!("{} rows", self.table.len()))
        }
    }
    state! { struct Middle as MiddleTx { deep: Deep } }
    impl Rule for Middle {}
    state! { struct Top as TopTx { middle: Middle, count: Value<i32> } }
    impl Rule for Top {
        fn check(&self) -> Result<(), &'static str> {
            if *self.count == 0 {
                Ok(())
            } else {
                Err("none")
            }
        }
    }
    let top = |table: [i32; 3], map, sorted, value, count| {
        let deep = Deep {
            table: table.map(Low).into_iter().collect(),
            map: [('a', Low(1)), ('z', Low(map))].into_iter().collect(),
            sorted: [((1, 2), Low(1)), ((3, 4), Low(sorted))].into_iter().collect(),
            value: Some(Low(value)).into(),
        };
        Top { middle: Middle { deep }, count: Value::new(count) }
    };
    #[allow(clippy::type_complexity)]
    let cases: [(&dyn Fn(&mut DeepTx), Top, &str); 4] = [
        (&|d| d.table[2].0 = 11, top([1, 1, 11], 1, 1, 1, 0), "table[2]"),
        (&|d| d.map.get_mut(&'z').unwrap().0 = 11, top([1; 3], 11, 1, 1, 0), "map['z']"),
        (&|d| d.sorted.get_mut(&(3, 4)).unwrap().0 = 11, top([1; 3], 1, 11, 1, 0), "sorted[(3, 4)]"),
        (&|d| *d.value = Some(Low(11)), top([1; 3], 1, 1, 11, 0), "value"),
    ];
    let good = Store::new(top([1; 3], 1, 1, 1, 0)).unwrap();
    for (change, wrong_start, place) in cases {
        let changed = good
            .atomic(|t| {
                change(&mut t.middle.deep);
                Ok::<_, Broken>(())
            })
            .unwrap_err();
        for b in [changed, Store::new(wrong_start).map(|_| ()).unwrap_err()] {
            assert_eq!(b.to_string(), format!("rule broken: low, in middle.deep.{place} (11 is not under 10)"));
        }
    }
    // The rule of a state inside another, and of the whole state.
    let b = good
        .atomic(|t| {
            t.middle.deep.table.push(Low(1));
            Ok::<_, Broken>(())
        })
        .unwrap_err();
    assert_eq!(b.to_string(), "rule broken: short, in middle.deep (4 rows)");
    let b = Store::new(top([1; 3], 1, 1, 1, 5)).map(|_| ()).unwrap_err();
    assert_eq!((b.place().as_str(), b.details(), b.to_string().as_str()), ("", None, "rule broken: none"));
}
