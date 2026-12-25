# TapeTiles layout, version 1

A dataset is a folder of ordinary Parquet files plus one `manifest.json`. It holds one instrument: every trade, pre-computed bars at several zoom levels, and optionally volume by price. Any static host that supports HTTP Range requests can serve it.

The words MUST, SHOULD and MAY have their usual RFC 2119 meaning.

This document, the schema and the test data are dedicated to the public domain under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/).

## 1. Files

```text
manifest.json
trades/2023-03-000-<hash>.parquet
bars/1s/2023-03-000-<hash>.parquet
bars/5m/2023-000-<hash>.parquet
bars/1d/all-000-<hash>.parquet
bins/1m/2023-03-000-<hash>.parquet
```

A name is `<partition>-<part>-<hash>.parquet`:

- **partition**: `YYYY-MM`, `YYYY` or `all`, in UTC.
- **part**: a three-digit counter starting at `000`. It restarts for each partition. After `999` it grows to four digits.
- **hash**: the first 16 hex digits of the file's SHA-256.

Because the hash is in the name, a published file never changes and can be cached forever. Only `manifest.json` is replaced. Readers MUST take paths from the manifest and never build them.

| Data | Partition | Rows per row group | Row groups per part |
|---|---|---|---|
| trades | month | 16,384 | 128 |
| bars 1s, 10s, 1m | month | 4,096 | 64 |
| bars 5m, 30m | year | 4,096 | 64 |
| bars 4h, 1d | all | 4,096 | 64 |
| bins | month | 8,192 | 128 |

A part is closed when it reaches its limit, and a new one starts. This bounds the size of every Parquet footer, which a browser must download before it can read any rows. Every row group is full except the last one in a part.

## 2. Values

- **Integers only.** Prices and quantities are integers scaled by `price_decimals` and `qty_decimals` from the manifest. With `price_decimals: 2`, `6012345` means 60,123.45. The Parquet columns carry matching `DECIMAL` annotations, so DuckDB, Polars and pandas show the right numbers without reading the manifest.
- **Limit.** The absolute value of every INT64 decimal MUST be below 10^18. Every notional MUST be below 10^38. A writer MUST fail rather than wrap or round.
- **Time** is microseconds since 1970-01-01 UTC, from 0 up to 2^53 - 1. A writer MUST refuse finer times unless its user asks to cut them to whole microseconds. `source.changes` MUST then say so.
- **Price** MUST be greater than zero. Only the lower edge of a bin (section 5) may be zero. **Quantity** MUST be zero or greater.

## 3. Trades

| Column | Parquet type | Meaning |
|---|---|---|
| `ts` | INT64, TIMESTAMP(MICROS, UTC) | Execution time |
| `price` | INT64, DECIMAL(18, price_decimals) | |
| `qty` | INT64, DECIMAL(18, qty_decimals) | In the base asset |
| `side` | INT32 | Aggressor: 0 unknown, 1 buy, 2 sell |
| `id` | INT64 | Source trade id. The column is absent when `trades.has_ids` is false |

Rows are in source order. `ts` never decreases. **Many trades can share one `ts`, so time is not a key.** A trade's identity is its position: the number of rows before it. When present, `id` is zero or greater and strictly increases.

## 4. Bars

| Column | Parquet type | Meaning |
|---|---|---|
| `ts` | INT64, TIMESTAMP(MICROS, UTC) | Start of the bar, inclusive |
| `open` `high` `low` `close` | INT64, DECIMAL(18, price_decimals) | First, highest, lowest and last price in trade order |
| `volume_buy` `volume_sell` `volume_unknown` | INT64, DECIMAL(18, qty_decimals) | Base volume by aggressor |
| `count` | INT64 | Number of trades |
| `notional` | FIXED_LEN_BYTE_ARRAY(16), DECIMAL(38, price_decimals + qty_decimals) | Exact sum of price × quantity. VWAP is notional ÷ total volume, and undefined when that volume is zero |

- A trade belongs to the bar starting at `floor(ts / step) × step`. Bars align to the Unix epoch.
- **Bars with no trades are not stored.** A missing bar means no trades unless `gaps` says otherwise.
- `ts` strictly increases.
- Rebuilding a bar from the raw trades MUST give identical integers.

The standard levels are `1s 10s 1m 5m 30m 4h 1d`. Each step divides the next, so any level can be built exactly from the one below it.

A writer MAY leave out a level finer than `1m` when it saves little. The reference writer drops `1s` or `10s` when it would hold more than one bar per 8 trades, because reading the trades is then about as cheap. `1m` and coarser levels are always present.

**Other timeframes.** A reader builds a timeframe from the coarsest stored level whose step divides it: 15m from 5m, 7m from 1m. If no level divides it, the reader uses raw trades. The result is exact in every case.

**Time ranges.** Ranges include their start and exclude their end. A trade is in a range by its `ts`, and a bar or bin by its start. A reader MAY also return the bar already running at the start of the range, but it MUST say so.

## 5. Bins

Volume by price within each minute, for footprint charts and volume profiles. Present only when the writer was given a bin size.

| Column | Parquet type | Meaning |
|---|---|---|
| `ts` | INT64, TIMESTAMP(MICROS, UTC) | Start of the minute |
| `price` | INT64, DECIMAL(18, price_decimals) | Lower edge of the bin: `floor(price / bin_size) × bin_size` |
| `volume_buy` `volume_sell` `volume_unknown` | INT64, DECIMAL(18, qty_decimals) | |
| `count` | INT64 | |

Rows are sorted by `ts`, then `price`. Each pair appears once. Empty bins are not stored.

## 6. Parquet settings

All columns are REQUIRED and in the order shown above.

| Setting | Value |
|---|---|
| Compression | Snappy |
| Encoding of INT64 columns | DELTA_BINARY_PACKED |
| Encoding of `side` | Dictionary |
| Encoding of `notional` | BYTE_STREAM_SPLIT |
| Data pages | One per column chunk, in version 1 or 2 of the page format |
| Statistics | `ts` only, on the column chunk. Min and max MUST be present |
| Page indexes, bloom filters | None |

A reader finds rows by comparing its time range with the `ts` statistics of each row group, then fetches whole row groups.

## 7. Manifest

[`manifest.schema.json`](manifest.schema.json) defines the exact shape.

```json
{
  "format": "tapetiles",
  "version": 1,
  "generator": "tapetiles 0.1.0",
  "symbol": "ETH-USDC",
  "base": "ETH",
  "quote": "USDC",
  "price_decimals": 2,
  "qty_decimals": 6,
  "first": 1678406400000000,
  "last": 1678665599000000,
  "trades": {
    "rows": 250000,
    "has_ids": false,
    "files": [
      {
        "path": "trades/2023-03-000-0123456789abcdef.parquet",
        "sha256": "0123456789abcdef...",
        "rows": 250000,
        "first": 1678406400000000,
        "last": 1678665599000000,
        "bytes": 1300000,
        "footer_bytes": 5120
      }
    ]
  },
  "levels": [{ "name": "1m", "step": 60000000, "rows": 4320, "files": [] }],
  "bins": { "step": 60000000, "bin_size": 100, "rows": 90000, "files": [] },
  "gaps": [{ "from": 1678500000000000, "to": 1678503600000000, "kind": "halt", "note": "Exchange maintenance" }],
  "source": {
    "name": "Example source",
    "synthetic": false,
    "url": "https://example.com/data",
    "licence": "CC-BY-4.0",
    "attribution": "Example authors",
    "changes": "Converted to TapeTiles layout",
    "inputs": [{ "name": "trades.csv", "sha256": "...", "bytes": 1 }]
  }
}
```

- Times are microseconds. `first` and `last` on a file are the lowest and highest `ts` in it, both inclusive. For bars and bins that is the bar start.
- `files` are in time order. Neighbouring files of trades or bins MAY share a boundary `ts`, because many rows can have the same one. Bar files never do. A reader MUST include every file where `first < to` and `last >= from`.
- `footer_bytes` counts the Parquet footer, its 4-byte length and the final `PAR1`. A reader can fetch the whole footer in one request.
- `levels` are ordered from finest to coarsest.
- `bins` is `null` when absent. `bin_size` is in scaled price units.
- `gaps` lists periods known to be incomplete. `halt` means the market was closed. `missing` means trading may have happened but the data is absent. A gap includes `from`, excludes `to`, and is never empty. Gaps are ordered by `from` and never overlap, though one MAY start where the previous one ends. They are stated by whoever built the dataset and never guessed, so a trade inside a gap is not an error.
- `source.synthetic` is `true` when the trades were generated and never happened. A viewer MUST show that.
- Optional text fields are `null` when unknown.

Readers MUST reject an unknown `format` or `version`. They MUST ignore unknown fields.

## 8. Reproducibility

The same input and options MUST produce identical bytes from the same writer version, whatever the machine. Nothing records the current time, the machine or an absolute path.
