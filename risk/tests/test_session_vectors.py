"""The session vectors the on-chain exit clock is checked against are a fresh export of this package.

`tests/sessions_cross.rs` (Rust) recomputes every row of `tests/fixtures/sessions/python-session-vectors.csv`;
this test pins the other end: if `vigil_risk.sessions` changes, the committed vectors are stale and this fails
until `scripts/export_session_vectors.py` is re-run (and the Rust test re-checked).
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "export_session_vectors.py"


def _exporter():
    spec = importlib.util.spec_from_file_location("export_session_vectors", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_committed_calendar_is_a_fresh_export() -> None:
    m = _exporter()
    assert m.CALENDAR_FILE.read_text() == m.calendar_json()


def test_committed_vectors_are_a_fresh_export() -> None:
    m = _exporter()
    committed = m.VECTORS_FILE.read_text()
    assert committed == m.vectors_csv()
    rows = committed.splitlines()[1:]
    assert len(rows) > 15_000
    kinds = {r.rsplit(",", 1)[1] for r in rows}
    assert kinds == {"edge", "pre", "midnight", "dst", "random"}


def test_vectors_cover_both_years_and_every_session() -> None:
    m = _exporter()
    rows = [r.split(",") for r in m.VECTORS_FILE.read_text().splitlines()[1:]]
    ts = [int(r[0]) for r in rows]
    assert min(ts) >= int(m.START.timestamp()) and max(ts) < int(m.END.timestamp())
    assert {r[1] for r in rows} == {"OPEN", "OVERNIGHT", "WEEKEND"}
    assert {r[2] for r in rows} == {"pre", "regular", "post", "closed"}
    assert any(r[3] == "1" for r in rows)
