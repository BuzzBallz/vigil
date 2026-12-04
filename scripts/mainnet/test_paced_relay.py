"""Tests of scripts/mainnet/paced-relay.py against a stub endpoint. Standard library only:

    python3 -m unittest scripts/mainnet/test_paced_relay.py
"""
from __future__ import annotations

import base64
import importlib.util
import json
import os
import sys
import threading
import time
import unittest
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("paced_relay", Path(__file__).with_name("paced-relay.py"))
assert SPEC is not None and SPEC.loader is not None
relay = importlib.util.module_from_spec(SPEC)
sys.modules["paced_relay"] = relay
SPEC.loader.exec_module(relay)


class Stub(ThreadingHTTPServer):
    """An endpoint that records when each transaction arrives and refuses one in five."""

    daemon_threads = True
    request_queue_size = 1024

    def __init__(self) -> None:
        self.arrivals: list[tuple[float, str]] = []
        self.lock = threading.Lock()
        stub = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: object) -> None:  # noqa: A002
                return

            def do_POST(self) -> None:  # noqa: N802
                request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                if request["method"] == "sendTransaction":
                    with stub.lock:
                        stub.arrivals.append((time.monotonic(), request["params"][0]))
                        refuse = len(stub.arrivals) % 5 == 0
                    answer = (
                        {"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32002, "message": "Blockhash not found"}}
                        if refuse
                        else {"jsonrpc": "2.0", "id": request["id"], "result": "stub"}
                    )
                else:
                    answer = {"jsonrpc": "2.0", "id": request["id"], "result": {"echo": request["method"]}}
                data = json.dumps(answer).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        super().__init__(("127.0.0.1", 0), Handler)


def transaction() -> tuple[str, str]:
    """A fake signed transaction: its signature in base58 and its wire bytes in base64."""
    signature = os.urandom(64)
    return relay.b58encode(signature), base64.b64encode(bytes([1]) + signature + os.urandom(180)).decode()


class PacedRelay(unittest.TestCase):
    def setUp(self) -> None:
        self.stub = Stub()
        threading.Thread(target=self.stub.serve_forever, daemon=True).start()
        upstream = relay.Upstream(f"http://127.0.0.1:{self.stub.server_address[1]}", connections=2, timeout=10.0)
        self.relay = relay.Relay(upstream, send_rate=20.0, method_rate=50.0, global_rate=100.0,
                                 stale_after=1.5, resend_after=0.6)
        threading.Thread(target=self.relay.worker, daemon=True).start()
        self.server = relay.Server(("127.0.0.1", 0), relay.make_handler(self.relay, verbose=False))
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def tearDown(self) -> None:
        self.server.shutdown()
        self.stub.shutdown()

    def post(self, method: str, params: list[object]) -> dict[str, object]:
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
        request = urllib.request.Request(self.url, data=body, headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=10) as response:
            return json.loads(response.read())

    def test_base58_round_trips_and_matches_known_values(self) -> None:
        self.assertEqual(relay.b58encode(bytes(64)), "1" * 64)
        address = "XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM"
        self.assertEqual(len(relay.b58decode(address)), 32)
        self.assertEqual(relay.b58encode(relay.b58decode(address)), address)
        for _ in range(100):
            raw = os.urandom(64)
            self.assertEqual(relay.b58decode(relay.b58encode(raw)), raw)

    def test_the_signature_is_read_from_both_encodings_and_garbage_is_refused(self) -> None:
        signature, wire = transaction()
        self.assertEqual(relay.first_signature([wire, {"encoding": "base64"}]), signature)
        self.assertEqual(relay.first_signature([relay.b58encode(base64.b64decode(wire))]), signature)
        for bad in ([], [42], ["AA==", {"encoding": "base64"}], [wire, {"encoding": "hex"}]):
            with self.assertRaises((ValueError, TypeError)):
                relay.first_signature(bad)

    def test_a_transaction_is_answered_at_once_with_its_own_signature(self) -> None:
        signature, wire = transaction()
        started = time.monotonic()
        answer = self.post("sendTransaction", [wire, {"encoding": "base64"}])
        self.assertEqual(answer["result"], signature)
        self.assertLess(time.monotonic() - started, 0.5)

    def test_other_calls_pass_through_unchanged(self) -> None:
        self.assertEqual(self.post("getLatestBlockhash", [])["result"], {"echo": "getLatestBlockhash"})

    def test_a_resent_transaction_is_forwarded_once_then_again_only_after_the_delay(self) -> None:
        _, wire = transaction()
        for _ in range(5):
            self.post("sendTransaction", [wire, {"encoding": "base64"}])
        time.sleep(0.3)
        self.assertEqual(len(self.stub.arrivals), 1)
        time.sleep(0.5)
        self.post("sendTransaction", [wire, {"encoding": "base64"}])
        time.sleep(0.3)
        self.assertEqual(len(self.stub.arrivals), 2)

    def test_the_queue_is_paced_goes_on_after_a_refusal_and_drops_what_waited_too_long(self) -> None:
        wires = [transaction()[1] for _ in range(60)]
        for wire in wires:
            self.post("sendTransaction", [wire, {"encoding": "base64"}])
        time.sleep(2.6)
        arrivals = [moment for moment, _ in self.stub.arrivals]
        # 20 a second for the 1.5 s a transaction may wait: about 30 of the 60, the rest dropped.
        self.assertGreater(len(arrivals), 24)
        self.assertLess(len(arrivals), 40)
        gaps = [later - earlier for earlier, later in zip(arrivals, arrivals[1:])]
        self.assertGreater(min(gaps), 0.03)
        counters = self.relay.counters.snapshot()
        self.assertEqual(counters["stale"], 60 - len(arrivals))
        # one answer in five was a refusal: the sender logged it and went on.
        self.assertGreaterEqual(counters["rpc_errors"], len(arrivals) // 5)
        self.assertEqual(counters["forwarded"], len(arrivals))


if __name__ == "__main__":
    unittest.main()
