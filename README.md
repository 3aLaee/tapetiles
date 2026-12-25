<div align="center">

# TapeTiles

**Map tiles for market data**

Open 50 million trades in 0.2 seconds, then zoom down to a single one.<br>
Straight from static files, with no backend.

[![Tests](https://github.com/3aLaee/tapetiles/actions/workflows/ci.yml/badge.svg)](https://github.com/3aLaee/tapetiles/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/Rust-b7410e?logo=rust&logoColor=white)
![TypeScript](https://img.shields.io/badge/TypeScript-3178c6?logo=typescript&logoColor=white)
![Apache Parquet](https://img.shields.io/badge/Apache_Parquet-50abf1?logo=apacheparquet&logoColor=white)
![Reader size](https://img.shields.io/badge/reader-17_KB-2ea44f)
![Status](https://img.shields.io/badge/status-early_development-orange)
[![License](https://img.shields.io/badge/license-MIT_or_Apache_2.0-blue)](#license)

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/zoom-dark.webp">
  <img src="docs/zoom-light.webp" width="840" alt="Zooming from 21 months of candles into a crash, down to its single trades">
</picture>
</p>

</div>

TapeTiles makes huge trade histories fast to open and fast to explore. Like a map site, it sends only the tiles on your screen. The first chart of 50 million trades is a 59 KB download, where the same trades as CSV are 2 GB.

A Rust program cuts your trade files into tiles, any static host serves them, and a 17 KB TypeScript reader loads them into your chart.

## How fast is it?

| Network | First chart | New zoom | Same zoom again |
|---|---|---|---|
| 10 Mbps | 225 ms | 246 ms | 1 ms or less |
| 20 Mbps | 159 ms | 171 ms | 1 ms or less |
| 100 Mbps | 63 ms | 66 ms | 1 ms or less |

<sub>Median time to fetch and decode, with 50 million synthetic trades on [simulated networks](bench/measure.mjs). A first visit to a real site also has to set up the connection.</sub>

Packing is fast too: 50 million trades take about a minute on a desktop PC.

## How does it compare?

Zooming all the way in downloads 3,000 times less than the same trades as CSV, and over 450 times less than Parquet.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/download-dark.svg">
  <img src="docs/download-light.svg" width="800" alt="Download needed to zoom from 21 months to single trades: CSV 1,953 MB, gzipped CSV 408 MB, Parquet 299 MB, TapeTiles 0.6 MB">
</picture>

## Input

| `--source` | Files |
|---|---|
| `csv` | CSV with a header row, plain or in a `.zip` |
| `parquet` | Parquet with one row per trade |
| `binance-spot` | Binance spot `trades` downloads (not yet tested with real files) |

One row per trade, oldest first:

```csv
time,price,qty,side
1704187800125,42150.10,0.015,buy
1704187800125,42150.20,0.200,buy
1704187801480,42149.90,0.031,sell
```

Pack it and serve it, with [Rust](https://rustup.rs) installed:

```bash
cargo install --path crates/cli

tapetiles pack trades.csv --source csv --symbol BTC-USD --side-column side --output btc-usd
tapetiles serve btc-usd
```

Then show it in your own chart with the [TypeScript reader](js/README.md).

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. The [file layout](spec/LAYOUT.md) and the test data are [CC0](https://creativecommons.org/publicdomain/zero/1.0/).
