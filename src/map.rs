use crate::{check_row, Broken, Part, Rule};
use std::borrow::Borrow;
use std::collections::{hash_map, HashMap};
use std::fmt;
use std::hash::Hash;
use std::ops::Index;

/// Rows found by key, like a `HashMap`, whose changes can be undone.
///
/// Read it with [`Map::get`], [`Map::iter`] or `map[&key]`. Change it inside
/// [`Store::atomic`](crate::Store::atomic), through [`MapTx`].
#[derive(Clone)]
pub struct Map<K, T> {
    rows: HashMap<K, T>,
    /// Keys in the order they changed, each with its row just before.
    journal: Vec<(K, Option<T>)>,
}

impl<K, T> Map<K, T> {
    /// No rows.
    pub fn new() -> Self {
        HashMap::new().into()
    }
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// All the rows, in no particular order.
    pub fn iter(&self) -> hash_map::Iter<'_, K, T> {
        self.rows.iter()
    }
}
impl<K: Hash + Eq, T> Map<K, T> {
    /// The row with this key, if there is one.
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
    {
        self.rows.get(key)
    }
    /// Is there a row with this key?
    pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.rows.contains_key(key)
    }
}

impl<K, T> From<HashMap<K, T>> for Map<K, T> {
    fn from(rows: HashMap<K, T>) -> Self {
        Map { rows, journal: Vec::new() }
    }
}
impl<K, T> From<Map<K, T>> for HashMap<K, T> {
    fn from(m: Map<K, T>) -> Self {
        m.rows
    }
}
impl<K: Hash + Eq, T> FromIterator<(K, T)> for Map<K, T> {
    fn from_iter<I: IntoIterator<Item = (K, T)>>(rows: I) -> Self {
        HashMap::from_iter(rows).into()
    }
}
impl<K, T> Default for Map<K, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<K: fmt::Debug, T: fmt::Debug> fmt::Debug for Map<K, T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.rows.fmt(f)
    }
}
impl<K: Hash + Eq, T: PartialEq> PartialEq for Map<K, T> {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
    }
}
impl<K: Hash + Eq, T: Eq> Eq for Map<K, T> {}
impl<K: Hash + Eq + Borrow<Q>, Q: Hash + Eq + ?Sized, T> Index<&Q> for Map<K, T> {
    type Output = T;
    fn index(&self, key: &Q) -> &T {
        &self.rows[key]
    }
}
impl<'a, K, T> IntoIterator for &'a Map<K, T> {
    type Item = (&'a K, &'a T);
    type IntoIter = hash_map::Iter<'a, K, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K: Hash + Eq + Clone + fmt::Debug, T: Rule + Clone> Part for Map<K, T> {
    type Tx<'a>
        = MapTx<'a, K, T>
    where
        K: 'a,
        T: 'a;
    fn tx(&mut self) -> MapTx<'_, K, T> {
        MapTx { map: self }
    }
    fn check_changes(&self) -> Result<(), Broken> {
        self.journal.iter().try_for_each(|(k, _)| self.rows.get(k).map_or(Ok(()), |row| check_row(k, row)))
    }
    fn check_all(&self) -> Result<(), Broken> {
        self.rows.iter().try_for_each(|(k, row)| check_row(k, row))
    }
    fn rollback(&mut self) {
        while let Some((key, old)) = self.journal.pop() {
            match old {
                Some(row) => drop(self.rows.insert(key, row)),
                None => drop(self.rows.remove(&key)),
            }
        }
    }
    fn commit(&mut self) {
        self.journal.clear();
    }
}

/// Changes to a [`Map`] in progress.
pub struct MapTx<'a, K, T> {
    map: &'a mut Map<K, T>,
}

impl<K: Hash + Eq + Clone, T: Clone> MapTx<'_, K, T> {
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.map.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    /// All the rows, in no particular order, to read them.
    pub fn iter(&self) -> hash_map::Iter<'_, K, T> {
        self.map.iter()
    }
    /// The row with this key, if there is one.
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
    {
        self.map.get(key)
    }
    /// Is there a row with this key?
    pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.map.contains_key(key)
    }
    /// The row with this key, to change it, if there is one.
    pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut T>
    where
        K: Borrow<Q>,
    {
        let Map { rows, journal } = &mut *self.map;
        // Changing the same row several times in a row is common: its first value is enough.
        if !matches!(journal.last(), Some((last, Some(_))) if last.borrow() == key) {
            let (key, row) = rows.get_key_value(key)?;
            journal.push((key.clone(), Some(row.clone())));
        }
        rows.get_mut(key)
    }
    /// Adds a row, or replaces the one with this key. Returns the row replaced.
    pub fn insert(&mut self, key: K, row: T) -> Option<T> {
        let old = self.map.rows.get(&key).cloned();
        self.map.journal.push((key.clone(), old.clone()));
        self.map.rows.insert(key, row);
        old
    }
    /// Removes the row with this key, and returns it.
    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<T>
    where
        K: Borrow<Q>,
    {
        let row = self.map.rows.get(key)?.clone();
        self.map.journal.extend(self.map.rows.remove_entry(key).map(|(k, old)| (k, Some(old))));
        Some(row)
    }
}
