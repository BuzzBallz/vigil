"""Fetch Phoenix's mainnet PerpAssetMap once, read-only, and Phoenix's API values for the same markets.

Writes into the directory given as the only argument:
  - mainnet.bin.gz  gzip (mtime 0) of the raw account data, byte for byte;
  - mainnet.json    slot, owner, lamports, length and SHA-256 of the raw data, fetch time, and for each
                    market the API answers of /v1/market/{s}/mark-price and /v1/view/exchange/market/{s}
                    (the endpoints our read-only mainnet measurements of 1 to 2 Dec 2026 used).

Nothing is signed or sent: one getAccountInfo on the public RPC, then GETs on Phoenix's public API.
Stdlib only. Run with `python3 -I tests/tools/fetch_perp_asset_map.py tests/fixtures/perp-asset-map`.
"""
from __future__ import annotations

import base64
import gzip
import hashlib
import http.client
import json
import sys
import time
import urllib.request
from pathlib import Path

RPC = "https://api.mainnet-beta.solana.com"
API = "https://perp-api.phoenix.trade"
PAM = "2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC"
UA = "research-client/1.0"
SYMBOLS = ["NVDA", "TSLA", "SPY", "QQQ", "AAPL", "GOOGL", "META", "MU", "CRCL"]
# Fields of the market view kept in the fixture (the rest is descriptive text).
MARKET_FIELDS = ["symbol", "assetId", "marketStatus", "commodityMetadata", "marketPubkey", "splinePubkey",
                 "tickSize", "baseLotsDecimals", "openInterestCapBaseLots", "statsSnapshot"]


def http_json(url: str, body: dict | None = None) -> dict:
    """One request, retried after 1, 2, 4 and 8 s on a network error or a truncated body."""
    data = json.dumps(body).encode() if body is not None else None
    headers = {"User-Agent": UA, "Accept": "application/json"}
    if data is not None:
        headers["Content-Type"] = "application/json"
    for delay in (1, 2, 4, 8, None):
        request = urllib.request.Request(url, data=data, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                return json.loads(response.read())
        except (OSError, http.client.HTTPException, json.JSONDecodeError) as error:
            if delay is None:
                raise
            print(f"retry in {delay} s after {type(error).__name__}: {url}", file=sys.stderr)
            time.sleep(delay)
    raise RuntimeError("unreachable")


def main(out_dir: Path) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    fetched_at = time.time()
    answer = http_json(RPC, {"jsonrpc": "2.0", "id": 1, "method": "getAccountInfo",
                             "params": [PAM, {"encoding": "base64", "commitment": "confirmed"}]})
    if "error" in answer:
        raise SystemExit(f"RPC error: {answer['error']}")
    result = answer["result"]
    value = result["value"]
    raw = base64.b64decode(value["data"][0])
    marks = {}
    for symbol in SYMBOLS:
        marks[symbol] = http_json(f"{API}/v1/market/{symbol}/mark-price")
        time.sleep(0.3)
    markets = {}
    for symbol in SYMBOLS:
        view = http_json(f"{API}/v1/view/exchange/market/{symbol}")
        markets[symbol] = {key: view.get(key) for key in MARKET_FIELDS}
        time.sleep(0.3)
    (out_dir / "mainnet.bin.gz").write_bytes(gzip.compress(raw, mtime=0))
    meta = {
        "address": PAM,
        "rpc": RPC,
        "slot": result["context"]["slot"],
        "fetched_at_unix": round(fetched_at, 3),
        "fetched_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(fetched_at)),
        "owner": value["owner"],
        "lamports": value["lamports"],
        "executable": value["executable"],
        "length": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "api": API,
        "api_mark_price": marks,
        "api_market": markets,
    }
    (out_dir / "mainnet.json").write_text(json.dumps(meta, indent=1, sort_keys=True) + "\n")
    print(f"slot {meta['slot']} length {meta['length']} sha256 {meta['sha256']}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: fetch_perp_asset_map.py OUT_DIR")
    main(Path(sys.argv[1]))
