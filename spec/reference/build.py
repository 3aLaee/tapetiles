# /// script
# requires-python = ">=3.12"
# dependencies = ["pyarrow==25.*"]
# ///
"""Independent reference writer for the TapeTiles layout.

It follows LAYOUT.md with the simplest possible logic and shares no code with the
Rust packer, so each one checks the other. It holds everything in memory and is
only meant for small synthetic datasets.

    uv run spec/reference/build.py spec/fixtures/synthetic
"""

import hashlib
import json
import random
import shutil
import sys
from collections import defaultdict
from datetime import UTC, datetime
from decimal import Decimal
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

SECOND = 1_000_000
MINUTE = 60 * SECOND
DAY = 86_400 * SECOND
LEVELS = {
    "1s": SECOND,
    "10s": 10 * SECOND,
    "1m": MINUTE,
    "5m": 5 * MINUTE,
    "30m": 30 * MINUTE,
    "4h": 240 * MINUTE,
    "1d": DAY,
}
PRICE_DECIMALS = 2
QTY_DECIMALS = 6
BIN_SIZE = 50
UNKNOWN, BUY, SELL = 0, 1, 2


def synthetic_trades():
    """Bursts of trades with shared timestamps, quiet periods and a price crash.

    Covers a year boundary, three months, and more than one row group of trades
    and of 1m bars in January.
    """
    rng = random.Random(20260101)
    start = int(datetime(2023, 12, 30, tzinfo=UTC).timestamp()) * SECOND
    end = int(datetime(2024, 2, 3, tzinfo=UTC).timestamp()) * SECOND
    quiet = (
        int(datetime(2024, 1, 10, 6, tzinfo=UTC).timestamp()) * SECOND,
        int(datetime(2024, 1, 10, 9, tzinfo=UTC).timestamp()) * SECOND,
    )
    trades, price, trade_id, ts = [], 230_000, 1_000, start
    while ts < end:
        if not quiet[0] <= ts < quiet[1]:
            crash = datetime(2024, 1, 20, tzinfo=UTC).timestamp() * SECOND <= ts < start + 22 * DAY
            when = ts
            for _ in range(rng.randint(1, 24)):
                when += rng.choice([0, 0, 0, rng.randint(1, 60_000)])
                price = max(1_000, price + rng.randint(-60, 25 if crash else 60))
                side = rng.choices([UNKNOWN, BUY, SELL], [1, 10, 10])[0]
                qty = 0 if rng.random() < 0.001 else int(rng.lognormvariate(13, 2)) + 1
                trades.append((when, price, qty, side, trade_id))
                trade_id += rng.choices([1, 2, 500], [500, 5, 1])[0]
            ts = max(ts, when)
        ts += rng.randint(SECOND, 13 * MINUTE)
    return trades


def bars(trades, step):
    groups = defaultdict(list)
    for trade in trades:
        groups[trade[0] // step * step].append(trade)
    rows = []
    for ts, group in sorted(groups.items()):
        prices = [trade[1] for trade in group]
        volume = [sum(trade[2] for trade in group if trade[3] == side) for side in (BUY, SELL, UNKNOWN)]
        notional = sum(trade[1] * trade[2] for trade in group)
        rows.append((ts, prices[0], max(prices), min(prices), prices[-1], *volume, len(group), notional))
    return rows


def bins(trades):
    groups = defaultdict(lambda: [0, 0, 0, 0])
    for ts, price, qty, side, _ in trades:
        cell = groups[ts // MINUTE * MINUTE, price // BIN_SIZE * BIN_SIZE]
        cell[(BUY, SELL, UNKNOWN).index(side)] += qty
        cell[3] += 1
    return [(*key, *cell) for key, cell in sorted(groups.items())]


TIME = pa.timestamp("us", tz="UTC")
PRICE = pa.decimal128(18, PRICE_DECIMALS)
QTY = pa.decimal128(18, QTY_DECIMALS)
NOTIONAL = pa.decimal128(38, PRICE_DECIMALS + QTY_DECIMALS)
VOLUMES = [("volume_buy", QTY), ("volume_sell", QTY), ("volume_unknown", QTY), ("count", pa.int64())]
TRADE_COLUMNS = [("ts", TIME), ("price", PRICE), ("qty", QTY), ("side", pa.int32()), ("id", pa.int64())]
BAR_COLUMNS = [
    ("ts", TIME),
    *((name, PRICE) for name in ("open", "high", "low", "close")),
    *VOLUMES,
    ("notional", NOTIONAL),
]
BIN_COLUMNS = [("ts", TIME), ("price", PRICE), *VOLUMES]


def to_array(values, kind):
    if pa.types.is_decimal(kind):
        return pa.array([Decimal(value).scaleb(-kind.scale) for value in values], kind)
    return pa.array(values, kind)


def partition_name(ts, partition):
    moment = datetime.fromtimestamp(ts // SECOND, UTC)
    return {"month": f"{moment:%Y-%m}", "year": f"{moment:%Y}", "all": "all"}[partition]


def write(root, folder, columns, rows, partition, rows_per_group, groups_per_file):
    partitions = defaultdict(list)
    for row in rows:
        partitions[partition_name(row[0], partition)].append(row)
    schema = pa.schema([pa.field(name, kind, nullable=False) for name, kind in columns])
    special = {"side": None, "notional": "BYTE_STREAM_SPLIT"}
    encodings = {name: special.get(name, "DELTA_BINARY_PACKED") for name, _ in columns if name != "side"}
    (root / folder).mkdir(parents=True)
    files = []
    for name, members in partitions.items():
        size = rows_per_group * groups_per_file
        for part, offset in enumerate(range(0, len(members), size)):
            chunk = members[offset : offset + size]
            arrays = [to_array(list(values), kind) for values, (_, kind) in zip(zip(*chunk), columns)]
            sink = pa.BufferOutputStream()
            pq.write_table(
                pa.Table.from_arrays(arrays, schema=schema),
                sink,
                row_group_size=rows_per_group,
                compression="snappy",
                use_dictionary=["side"] if folder == "trades" else False,
                column_encoding=encodings,
                write_statistics=["ts"],
                data_page_size=1 << 30,
                max_rows_per_page=rows_per_group,
                store_decimal_as_integer=True,
                store_schema=False,
            )
            data = sink.getvalue().to_pybytes()
            digest = hashlib.sha256(data).hexdigest()
            path = f"{folder}/{name}-{part:03}-{digest[:16]}.parquet"
            (root / path).write_bytes(data)
            files.append(
                {
                    "path": path,
                    "sha256": digest,
                    "rows": len(chunk),
                    "first": chunk[0][0],
                    "last": chunk[-1][0],
                    "bytes": len(data),
                    "footer_bytes": int.from_bytes(data[-8:-4], "little") + 8,
                }
            )
    return files


def build(root):
    trades = synthetic_trades()
    levels = []
    for name, step in LEVELS.items():
        rows = bars(trades, step)
        if step < MINUTE and len(rows) * 8 > len(trades):
            continue
        partition = "month" if step <= MINUTE else "year" if step <= 30 * MINUTE else "all"
        files = write(root, f"bars/{name}", BAR_COLUMNS, rows, partition, 4_096, 64)
        levels.append({"name": name, "step": step, "rows": len(rows), "files": files})
    bin_rows = bins(trades)
    manifest = {
        "format": "tapetiles",
        "version": 1,
        "generator": "spec/reference/build.py",
        "symbol": "SYNTH-USD",
        "base": "SYNTH",
        "quote": "USD",
        "price_decimals": PRICE_DECIMALS,
        "qty_decimals": QTY_DECIMALS,
        "first": trades[0][0],
        "last": trades[-1][0],
        "trades": {
            "rows": len(trades),
            "has_ids": True,
            "files": write(root, "trades", TRADE_COLUMNS, trades, "month", 16_384, 128),
        },
        "levels": levels,
        "bins": {
            "step": MINUTE,
            "bin_size": BIN_SIZE,
            "rows": len(bin_rows),
            "files": write(root, "bins/1m", BIN_COLUMNS, bin_rows, "month", 8_192, 128),
        },
        "gaps": [
            {
                "from": int(datetime(2024, 1, 10, 6, tzinfo=UTC).timestamp()) * SECOND,
                "to": int(datetime(2024, 1, 10, 9, tzinfo=UTC).timestamp()) * SECOND,
                "kind": "halt",
                "note": "Synthetic halt",
            }
        ],
        "source": {
            "name": "Synthetic trades",
            "synthetic": True,
            "url": None,
            "licence": "CC0-1.0",
            "attribution": None,
            "changes": None,
            "inputs": [],
        },
    }
    (root / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    return manifest


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: build.py <output folder>")
    root = Path(sys.argv[1])
    if root.exists():
        if not (root / "manifest.json").is_file():
            sys.exit(f"{root} exists and is not a dataset; refusing to replace it")
        shutil.rmtree(root)
    root.mkdir(parents=True)
    manifest = build(root)
    size = sum(path.stat().st_size for path in root.rglob("*") if path.is_file())
    levels = ", ".join(f"{level['name']} {level['rows']}" for level in manifest["levels"])
    print(f"{manifest['trades']['rows']} trades, bars: {levels}, bins {manifest['bins']['rows']}, {size} bytes")


if __name__ == "__main__":
    main()
