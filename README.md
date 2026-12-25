# TapeTiles

**Map tiles for market data.** Scroll from years of history down to a single trade, from static files. No database, no API, no server to run.

A map site never sends you the whole planet. It sends the few tiles on your screen, at the zoom level you are looking at. TapeTiles does the same for trades: a Rust program turns trade files into a folder of tiles, any static host serves the folder, and a 17 KB TypeScript reader fetches only what is in view.

> **Status: early development.** The parts below work and are tested, but nothing is published yet and the layout may still change.

## How fast is it?

Measured on a synthetic market with 50 million trades. The whole dataset is 494 MB, and the first full view of it downloads 59 KB.

| Network | First view, typical | New zoom, typical | 95% of new zooms within | Zoom already in memory |
|---|---|---|---|---|
| 10 Mbps, 80 ms | 225 ms | 246 ms | 335 ms | 1 ms or less |
| 20 Mbps, 60 ms | 159 ms | 171 ms | 217 ms | 1 ms or less |
| 100 Mbps, 20 ms | 63 ms | 66 ms | 81 ms | 1 ms or less |

Each row covers 12 sessions with 70 zooms that needed the network. The networks are simulated, without the cost of setting up a connection, so a first visit to a real site is slower. Times cover fetching and decoding, not drawing. Repeat the test with [`bench/measure.mjs`](bench/measure.mjs).

Packing those 50 million trades took 55 seconds on a busy desktop PC. Checking all of them again took 10 to 13 seconds.

## Quick start

You need [Rust](https://rustup.rs) and Node 22 or later. Build the program and pack some trades:

```bash
cargo install --path crates/cli

tapetiles pack trades.csv --source csv --symbol BTC-USD --side-column side --output btc-usd
tapetiles verify btc-usd
tapetiles serve btc-usd
```

`serve` is for trying things out on your own computer. To publish a dataset, upload its folder to any static host.

`trades.csv` needs a header and one row per trade, oldest first. Times are numbers: seconds, milliseconds, microseconds or nanoseconds since 1970. The layout stores microseconds, so finer times are refused unless you add `--shorten-times`.

```csv
time,price,qty,side
1704187800125,42150.10,0.015,buy
1704187800125,42150.20,0.200,buy
1704187801480,42149.90,0.031,sell
```

Then read it from a page:

```ts
import { open } from 'tapetiles'

const market = await open('http://localhost:8080/manifest.json')
const { first, end } = market.info

// Bars or single trades, whichever suits the width of the chart.
const view = await market.view({ from: first, to: end, width: 1200 })
```

The reader works with any chart library. For lightweight-charts there is a ready-made connection that loads more detail as the user zooms. See the [reader's documentation](js/README.md).

To try the demo with the test data in this repository:

```bash
npm ci
npm run dev -w demo
```

## What you get

- **Exact numbers.** Prices, quantities and totals are stored and added up as integers with a fixed number of decimals. The browser turns each result into an ordinary number once, at the end. The packer never sorts, drops or repairs anything on its own. Input it cannot store exactly is an error that names the file and row.
- **A dataset you can check.** `tapetiles verify` checks every file's hash, then recomputes every bar from the trades and compares them all.
- **Any timeframe.** Bars are stored at up to seven levels, from one second to one day. Others, such as 7 minutes, are built from them and are still exact.
- **Volume by price** for footprint charts, when you pack with `--bin-size`.
- **No new file format.** The tiles are ordinary Parquet files with a `manifest.json`, so your research tools read them too:

  ```sql
  SELECT side, count(*), sum(qty) FROM 'btc-usd/trades/*.parquet' GROUP BY side;
  ```

- **Cheap hosting.** Data files never change once written, so they can be cached for ever. The host needs to support Range requests, and CORS if the page is on another domain.

## Input

| `--source` | Files |
|---|---|
| `csv` | CSV with a header row, plain or in a `.zip` |
| `parquet` | Parquet with one row per trade, uncompressed or with Snappy or gzip |
| `binance-spot` | Binance spot `trades` downloads. Tested only with made-up files so far |

Another exchange is one Rust trait to implement, [`TradeSource`](crates/pack/src/source/mod.rs). Check what you may do with data before you publish it: many exchanges do not allow you to share their downloads.

## What it is not

- **Not live.** It is for historical data. Adding new trades means packing again.
- **Not for one-minute candles alone.** If you do not need single trades or volume by price, a plain file of candles is simpler.
- **Not a chart.** It feeds the chart you already use.
- **One instrument per dataset.** There is no order book data.

## In this repository

| Folder | Contents |
|---|---|
| [`spec`](spec/LAYOUT.md) | The layout, a JSON Schema for the manifest, and test data with an independent Python writer |
| `crates/core` | Exact bars, bins, timeframes and the manifest |
| `crates/pack`, `crates/read` | Writing, reading and verifying datasets in Rust |
| `crates/cli` | The `tapetiles` program |
| [`js`](js/README.md) | The TypeScript reader and the lightweight-charts connection |
| `demo` | The demo page |
| `bench` | A synthetic market of any size, and the speed test |

```bash
cargo test --workspace                          # Rust
npm run build && npm run check && npm test      # TypeScript
scripts/end-to-end.sh target/debug/tapetiles    # Rust writes, TypeScript reads
```

On Windows, avoid the `x86_64-pc-windows-gnu` toolchain with its bundled linker. The programs it built crashed when they closed a file.

## Licence

Code is available under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. The layout in `spec/LAYOUT.md`, its schema and the test data are [CC0](https://creativecommons.org/publicdomain/zero/1.0/): use them for anything.
