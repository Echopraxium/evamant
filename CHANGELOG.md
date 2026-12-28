# Changelog

## 0.1.0 (not published yet)

- `Store`, with `atomic` and `read`
- `Store::plan`: a change with fallbacks, `.or(..).or(..).run()`
- `Table`, `Map`, `SortedMap` and `Value`, whose changes can be undone
- `iter_mut` to change every row of a `Table`
- `Rule`, for rows and for the whole state; an `Option` follows the rule of what it holds
- `Broken` says which rule, where (`accounts["ann"]`) and why (`Rule::details`)
- `state!`, with `on_commit`
- Examples: `market` (short), `orders` (a whole order book) and `oven` (an order that a surprise makes useless, before or
  after it starts), `reactor` (a toy nuclear plant),
  `delays` (how long a change waits), and `tokio-example`
- Works with Rust 1.74 and later
