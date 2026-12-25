# tapetiles

Reads a zoomable trade dataset from any static host. It fetches only the parts of the files that
the current view needs, and turns them into bars, trades or footprints. It runs in browsers and in
Node 22 or later. With its one dependency, [hyparquet](https://github.com/hyparam/hyparquet), it
adds about 17 KB (Brotli) to a page.

The dataset is a folder of Parquet files with a `manifest.json`, written by the TapeTiles builder.
The files never change after they are written, so the library is for historical data only. It has no
live updates.

## Quick start

```ts
import { open } from 'tapetiles'

const market = await open('https://example.com/btc-usd/manifest.json')
const { first, end } = market.info

const view = await market.view({ from: first, to: end, width: 1200 })
if (view.kind === 'bars') console.log(view.timeframe, view.time, view.close)
else console.log(view.time, view.price, view.side)
```

Times are milliseconds since 1970 in UTC, or `Date` objects. Fractions of a millisecond are kept.
Ranges include `from` and exclude `to`, so `first` to `end` is everything, while `last`, the time of
the last trade, would leave that trade out. Results are columns (typed arrays) of equal length, and an
empty range gives empty columns.

## API

| Call                                                       | Result                                                                                                                                           |
| ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `open(url, options?)`                                      | A `Market`. Options: `signal`, `headers`, `fetch`, `cacheBytes` (64 MiB), `onFetch`.                                                             |
| `market.info`                                              | Symbol, `first`, `last` and `end`, stored timeframes, known gaps, source and licence.                                                            |
| `market.view({ from, to, width, maxTrades?, signal? })`    | Bars with at most two per CSS pixel, or single trades when about `maxTrades` (10,000) or fewer are in range. Set `maxTrades` to 0 for bars only. |
| `market.peek({ from, to, width, maxTrades? })`             | The best answer already in memory, or `null`. Never makes a request.                                                                             |
| `market.prefetch({ from, to, width, ... })`                | Loads the neighbouring pans and zooms at low priority. Never rejects.                                                                            |
| `market.bars({ from, to, timeframe, notional?, signal? })` | Bars of any whole number of `s`, `m`, `h` or `d`, such as `7m`.                                                                                  |
| `market.trades({ from, to, limit?, signal? })`             | Every trade in the range, or an error above `limit` (50,000).                                                                                    |
| `market.footprint({ from, to, timeframe, signal? })`       | Volume by price in each bar. The timeframe must be whole minutes.                                                                                |
| `market.stats`                                             | Completed requests, bytes received, and calls answered from memory.                                                                              |
| `market.close()`                                           | Cancels what is running and frees the memory.                                                                                                    |

- Bars include the one already running at `from`, and are always complete. Periods without trades
  have no bar.
- `view` never returns more than `maxTrades` trades, but it can return bars when there are fewer.
  Counting would need a request, so the first check is an estimate that spreads the trades of a file,
  often a whole month, evenly over its time. It gets better once more of the file is known, so the
  same request can give bars first and trades later, above all in a quiet period.
- Totals are added up as exact integers and turned into a number once, at the end.
- A JavaScript number holds 15 digits for certain. Prices and quantities with more, such as those of
  tokens with 18 decimals, arrive as the nearest number.
- A timeframe that no stored level divides is built from single trades, which means a larger
  download. `bars` and `footprint` have no limit on the range, so keep it sensible.

To draw at once and refine when the data arrives:

```ts
let controller = new AbortController()

async function show(from: number, to: number, width: number) {
  controller.abort()
  controller = new AbortController()
  const { signal } = controller
  const request = { from, to, width, signal }
  const ready = market.peek(request)
  if (ready) draw(ready)
  try {
    draw(await market.view(request))
    void market.prefetch(request)
  } catch (error) {
    // The next call cancels this one, which is not an error.
    if (!signal.aborted) throw error
  }
}
```

## With lightweight-charts

`tapetiles/lightweight-charts` connects series of lightweight-charts 5 to a market. It picks the
timeframe that fits the zoom level and loads more bars as the user moves.

```ts
import { CandlestickSeries, createChart, HistogramSeries } from 'lightweight-charts'
import { connect } from 'tapetiles/lightweight-charts'

const { priceDecimals } = market.info
const chart = createChart(element, { timeScale: { timeVisible: true } })
const candles = chart.addSeries(CandlestickSeries, {
  priceFormat: { type: 'price', precision: priceDecimals, minMove: 10 ** -priceDecimals },
})
const volume = chart.addSeries(HistogramSeries, { priceScaleId: '' })

const disconnect = connect(market, { chart, candles, volume })
```

Options: `range` (what to show first), `minBarWidth` (4 pixels) and `onError`. Call `disconnect()`
before `chart.remove()`. Other series on the same chart may only use times of the same bars. New
bars that arrive while the user is dragging are drawn when the drag ends.

## Errors

Every error the library raises on purpose extends `TapeTilesError`. Arguments that make no sense
give a `RangeError` or `TypeError`, and a cancelled call rejects with the reason of its signal.

| Class                | Meaning                                                                                    |
| -------------------- | ------------------------------------------------------------------------------------------ |
| `ManifestError`      | The manifest is invalid, unsafe, or of an unsupported version.                             |
| `RequestError`       | A request failed. Has `url` and `status`, which is `null` when there was no usable answer. |
| `CorruptFileError`   | A file does not match the manifest or the layout. Has `path`; the message names the place. |
| `TooManyTradesError` | More trades than `limit`. Has `limit` and `count`, which is a lower bound.                 |
| `ClosedError`        | The market was closed.                                                                     |

Dropped connections, status 429 and 5xx, and requests that bring no data for 20 seconds are tried
three times in total. Nothing else is repeated. An error thrown by `onFetch` does not fail the
download. It is reported as an uncaught error of the page.

The library checks sizes, structure and order, but not the SHA-256 sums in the manifest. Text in
`market.info` comes from the dataset, so check that `source.url` is an `https:` address before you
link to it.

## Hosting

Any static host works if it supports:

- **Range requests** (`Range: bytes=...` answered with status 206). Without them, only files up to
  1 MiB can be read.
- **CORS**, when the page is on another origin: allow the origin and the `Range` request header.
  Expose `Content-Range` as well if you can, so that the library can check it.

Do not let the host compress the Parquet files. They can be cached for ever, because their names
change with their content. Let `manifest.json` be checked for changes on every visit.

The addresses of the data files are made from the manifest's address without its query string. When
that carries a signature or token which the files need as well, add it with the `fetch` option:

```ts
const { search } = new URL(signedUrl)
const market = await open(signedUrl, {
  fetch: (url, init) => fetch(new URL(search, String(url)), init),
})
```
