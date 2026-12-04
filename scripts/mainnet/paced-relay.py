#!/usr/bin/env python3
"""A local JSON-RPC relay that paces what `solana program deploy --use-rpc` sends to a public endpoint.

Why: `solana program deploy` sends several hundred write transactions at once. The public mainnet
endpoint allows about 4 `sendTransaction` a second per IP and answers the rest with HTTP 429, so a
deploy through it lands a few percent per attempt (measured on 2026-12-03: 5.5% in half an hour).
This relay sits between the CLI and the endpoint, on 127.0.0.1 only:

- `sendTransaction` is answered at once with the transaction's own signature and queued; one worker
  forwards the queue at a steady rate, skips a transaction already forwarded a moment ago, and drops
  one that has waited longer than a blockhash lives (the CLI re-signs those itself);
- every other call is passed through unchanged, under a per-method and a global rate.

It never sees a key: it relays transactions the CLI has already signed, and any change to their
bytes would only make the network refuse them. It builds nothing, signs nothing, stores nothing.
Standard library only. Logs give counts, never a transaction's content or the upstream URL.

Usage:
  python3 scripts/mainnet/paced-relay.py                      # listens on 127.0.0.1:8899
  solana program deploy ... --url http://127.0.0.1:8899 --use-rpc ...
"""
from __future__ import annotations

import argparse
import base64
import http.client
import json
import queue
import sys
import threading
import time
from collections import deque
from dataclasses import dataclass, field
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

ALPHABET = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
INDEX = {char: value for value, char in enumerate(ALPHABET)}


def b58encode(raw: bytes) -> str:
    """Bitcoin-alphabet base58, as Solana writes signatures and addresses."""
    number = int.from_bytes(raw, "big")
    digits = bytearray()
    while number:
        number, remainder = divmod(number, 58)
        digits.append(ALPHABET[remainder])
    zeros = len(raw) - len(raw.lstrip(b"\0"))
    return (ALPHABET[0:1] * zeros + bytes(reversed(digits))).decode("ascii")


def b58decode(text: str) -> bytes:
    number = 0
    for char in text.encode("ascii"):
        if char not in INDEX:
            raise ValueError("not base58")
        number = number * 58 + INDEX[char]
    zeros = len(text) - len(text.lstrip("1"))
    body = number.to_bytes((number.bit_length() + 7) // 8, "big")
    return b"\0" * zeros + body


def first_signature(params: list[object]) -> str:
    """The first signature of the wire transaction in a `sendTransaction` call, in base58."""
    if not params or not isinstance(params[0], str):
        raise ValueError("no transaction in params")
    config = params[1] if len(params) > 1 and isinstance(params[1], dict) else {}
    encoding = config.get("encoding", "base58")
    if encoding == "base64":
        wire = base64.b64decode(params[0], validate=True)
    elif encoding == "base58":
        wire = b58decode(params[0])
    else:
        raise ValueError("unknown encoding")
    # compact-u16 signature count: one byte below 128, which is every transaction a wallet signs.
    if len(wire) < 65 or not 1 <= wire[0] < 128:
        raise ValueError("not a signed transaction")
    return b58encode(wire[1:65])


class Pace:
    """At most `rate` passes a second; a caller waits its turn."""

    def __init__(self, rate: float) -> None:
        self._interval = 1.0 / rate
        self._next = 0.0
        self._lock = threading.Lock()

    def wait(self) -> None:
        with self._lock:
            now = time.monotonic()
            start = max(now, self._next)
            self._next = start + self._interval
        delay = start - now
        if delay > 0:
            time.sleep(delay)


@dataclass
class Counters:
    queued: int = 0
    forwarded: int = 0
    duplicates: int = 0
    stale: int = 0
    throttled: int = 0
    upstream_errors: int = 0
    rpc_errors: int = 0
    passed: int = 0
    lock: threading.Lock = field(default_factory=threading.Lock)

    def add(self, name: str, amount: int = 1) -> None:
        with self.lock:
            setattr(self, name, getattr(self, name) + amount)

    def snapshot(self) -> dict[str, int]:
        with self.lock:
            return {
                "queued": self.queued,
                "forwarded": self.forwarded,
                "duplicates": self.duplicates,
                "stale": self.stale,
                "throttled": self.throttled,
                "upstream_errors": self.upstream_errors,
                "rpc_errors": self.rpc_errors,
                "passed": self.passed,
            }


def log(level: str, message: str, **fields: object) -> None:
    entry = {"ts": datetime.now(timezone.utc).isoformat(timespec="milliseconds"), "level": level,
             "module": "paced-relay", "msg": message, **fields}
    print(json.dumps(entry), file=sys.stderr, flush=True)


class Upstream:
    """A few persistent connections to the endpoint, so the relay opens almost none per request."""

    def __init__(self, url: str, connections: int, timeout: float) -> None:
        parts = urlsplit(url)
        if parts.scheme not in ("http", "https") or not parts.hostname:
            raise ValueError("the upstream must be an http or https URL")
        self._secure = parts.scheme == "https"
        self._host = parts.hostname
        self._port = parts.port
        self._path = (parts.path or "/") + (f"?{parts.query}" if parts.query else "")
        self._timeout = timeout
        self._pool: queue.Queue[http.client.HTTPConnection | None] = queue.Queue()
        for _ in range(connections):
            self._pool.put(None)

    def _connect(self) -> http.client.HTTPConnection:
        factory = http.client.HTTPSConnection if self._secure else http.client.HTTPConnection
        return factory(self._host, self._port, timeout=self._timeout)

    def post(self, body: bytes) -> tuple[int, bytes, float]:
        """One POST. Returns (status, body, seconds the endpoint asks to wait, 0 if none)."""
        connection = self._pool.get()
        try:
            for attempt in (1, 2):
                if connection is None:
                    connection = self._connect()
                try:
                    connection.request("POST", self._path, body=body,
                                       headers={"Content-Type": "application/json"})
                    response = connection.getresponse()
                    data = response.read()
                    retry_after = response.getheader("Retry-After")
                    try:
                        wait = float(retry_after) if retry_after else 0.0
                    except ValueError:
                        wait = 0.0
                    return response.status, data, wait
                except (OSError, http.client.HTTPException):
                    # A connection the endpoint closed while idle: reopen once.
                    try:
                        connection.close()
                    finally:
                        connection = None
                    if attempt == 2:
                        raise
            raise OSError("unreachable")
        finally:
            self._pool.put(connection)


class Relay:
    def __init__(self, upstream: Upstream, send_rate: float, method_rate: float, global_rate: float,
                 stale_after: float, resend_after: float) -> None:
        self.upstream = upstream
        self.counters = Counters()
        self._send_pace = Pace(send_rate)
        self._global_pace = Pace(global_rate)
        self._method_rate = method_rate
        self._method_paces: dict[str, Pace] = {}
        self._paces_lock = threading.Lock()
        self._stale_after = stale_after
        self._resend_after = resend_after
        self._pending: deque[tuple[str, bytes, float]] = deque()
        self._state: dict[str, float] = {}  # signature -> time queued (negative) or forwarded
        self._lock = threading.Lock()
        self._wake = threading.Event()

    def _pace(self, method: str) -> Pace:
        with self._paces_lock:
            pace = self._method_paces.get(method)
            if pace is None:
                pace = self._method_paces[method] = Pace(self._method_rate)
            return pace

    def call(self, body: bytes, method: str, patient: bool) -> tuple[int, bytes]:
        """Passes one call through, waiting out HTTP 429 a few times."""
        waits = (1.0, 2.0, 4.0, 8.0) if patient else (1.0, 2.0)
        for backoff in (*waits, None):
            self._global_pace.wait()
            try:
                status, data, asked = self.upstream.post(body)
            except (OSError, http.client.HTTPException) as error:
                self.counters.add("upstream_errors")
                log("warn", "the endpoint could not be reached", method=method, error=type(error).__name__)
                if backoff is None:
                    raise
                time.sleep(backoff)
                continue
            if status != 429:
                return status, data
            self.counters.add("throttled")
            if backoff is None:
                return status, data
            time.sleep(max(backoff, min(asked, 15.0)))
        raise OSError("unreachable")

    def passthrough(self, body: bytes, method: str) -> tuple[int, bytes]:
        self._pace(method).wait()
        self.counters.add("passed")
        return self.call(body, method, patient=True)

    def submit(self, body: bytes, signature: str) -> None:
        """Queues one signed transaction unless it is already waiting or was just forwarded."""
        now = time.monotonic()
        with self._lock:
            known = self._state.get(signature)
            if known is not None and (known < 0 or now - known < self._resend_after):
                self.counters.add("duplicates")
                return
            self._state[signature] = -1.0
            self._pending.append((signature, body, now))
        self.counters.add("queued")
        self._wake.set()

    def worker(self) -> None:
        """Forwards the queue for ever. A failure on one transaction is logged and the loop goes on:
        a sender that died would leave the relay answering while nothing is forwarded."""
        while True:
            try:
                self._forward_next()
            except Exception as error:  # noqa: BLE001 - the loop must survive anything
                self.counters.add("upstream_errors")
                log("error", "the sender failed on one transaction and goes on", error=type(error).__name__)

    def _forward_next(self) -> None:
        with self._lock:
            item = self._pending.popleft() if self._pending else None
            if item is None:
                self._wake.clear()
        if item is None:
            self._wake.wait(timeout=1.0)
            return
        signature, body, queued_at = item
        if time.monotonic() - queued_at > self._stale_after:
            with self._lock:
                self._state.pop(signature, None)
            self.counters.add("stale")
            return
        self._send_pace.wait()
        try:
            status, data = self.call(body, "sendTransaction", patient=False)
        except (OSError, http.client.HTTPException):
            with self._lock:
                self._state.pop(signature, None)
            return
        with self._lock:
            self._state[signature] = time.monotonic()
            if len(self._state) > 20_000:
                cutoff = time.monotonic() - 300.0
                self._state = {k: v for k, v in self._state.items() if v < 0 or v > cutoff}
        if status == 429:
            return
        self.counters.add("forwarded")
        try:
            answer = json.loads(data)
        except ValueError:
            answer = {}
        if isinstance(answer, dict) and "error" in answer:
            self.counters.add("rpc_errors")
            error = answer["error"] if isinstance(answer["error"], dict) else {}
            log("debug", "the endpoint refused a transaction", code=error.get("code"),
                detail=str(error.get("message", ""))[:160])

    def reporter(self, every: float) -> None:
        previous: dict[str, int] = {}
        while True:
            time.sleep(every)
            current = self.counters.snapshot()
            if current != previous:
                with self._lock:
                    waiting = len(self._pending)
                log("info", "relay", waiting=waiting, **current)
                previous = current


def make_handler(relay: Relay, verbose: bool) -> type[BaseHTTPRequestHandler]:
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - the base class's name
            return

        def _answer(self, status: int, data: bytes) -> None:
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self) -> None:  # noqa: N802 - the base class's name
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                length = 0
            body = self.rfile.read(length) if length > 0 else b""
            try:
                request = json.loads(body)
            except ValueError:
                self._answer(400, b'{"jsonrpc":"2.0","error":{"code":-32700,"message":"parse error"},"id":null}')
                return
            method = request.get("method") if isinstance(request, dict) else "batch"
            try:
                if method == "sendTransaction":
                    params = request.get("params")
                    try:
                        signature = first_signature(params if isinstance(params, list) else [])
                    except (ValueError, TypeError):
                        signature = None
                    if signature is not None:
                        relay.submit(body, signature)
                        answer = {"jsonrpc": "2.0", "result": signature, "id": request.get("id")}
                        self._answer(200, json.dumps(answer).encode())
                        return
                status, data = relay.passthrough(body, str(method))
                if verbose:
                    log("debug", "passed through", method=str(method), status=status, bytes=len(data))
                self._answer(status, data)
            except (OSError, http.client.HTTPException) as error:
                log("error", "a call failed", method=str(method), error=type(error).__name__)
                answer = {"jsonrpc": "2.0", "id": request.get("id") if isinstance(request, dict) else None,
                          "error": {"code": -32000, "message": "paced-relay: the endpoint could not be reached"}}
                self._answer(502, json.dumps(answer).encode())

    return Handler


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 1024


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--port", type=int, default=8899)
    parser.add_argument("--upstream", default="https://api.mainnet-beta.solana.com",
                        help="the endpoint behind the relay (default: the public mainnet endpoint)")
    parser.add_argument("--send-rate", type=float, default=3.0, help="sendTransaction forwarded per second")
    parser.add_argument("--method-rate", type=float, default=3.0, help="calls per second for each other method")
    parser.add_argument("--global-rate", type=float, default=8.0, help="calls per second in all")
    parser.add_argument("--stale-after", type=float, default=50.0,
                        help="seconds after which a queued transaction is dropped (its blockhash is about to expire)")
    parser.add_argument("--resend-after", type=float, default=30.0,
                        help="seconds before a transaction already forwarded may be forwarded again")
    parser.add_argument("--connections", type=int, default=4)
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()

    try:
        upstream = Upstream(args.upstream, args.connections, timeout=60.0)
    except ValueError as error:
        log("error", str(error))
        return 2
    relay = Relay(upstream, args.send_rate, args.method_rate, args.global_rate, args.stale_after, args.resend_after)
    threading.Thread(target=relay.worker, daemon=True, name="sender").start()
    threading.Thread(target=relay.reporter, args=(5.0,), daemon=True, name="reporter").start()
    server = Server(("127.0.0.1", args.port), make_handler(relay, args.verbose))
    log("info", "listening", address=f"http://127.0.0.1:{args.port}", send_rate=args.send_rate,
        method_rate=args.method_rate, global_rate=args.global_rate)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        log("info", "stopped", **relay.counters.snapshot())
    return 0


if __name__ == "__main__":
    sys.exit(main())
