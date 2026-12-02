"""The universe comes from the committed CSV, not from the internal research folder."""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from vigil_risk import universe as UV


def test_committed_csv_is_enough(tmp_path: Path) -> None:
    missing = tmp_path / "no-research" / "overlap.json"
    u = UV.load_universe(overlap_path=missing)
    assert len(u) == 55 and {"NVDA", "SPY", "ANT", "TLT", "BIL"} <= {x.symbol for x in u}
    assert sum(x.kind == "etf" for x in u) == 7 and not any(x.on_phoenix for x in u if x.symbol == "GLD")


def test_falls_back_to_overlap_json_only_when_the_csv_is_absent(tmp_path: Path) -> None:
    overlap = tmp_path / "overlap.json"
    overlap.write_text(json.dumps({"rows": [{"phoenix_symbol": "ZZZ", "kind": "pre-ipo", "name": "Z", "tokens": [1]}]}))
    u = UV.load_universe(csv_path=tmp_path / "absent.csv", overlap_path=overlap)
    assert [x.symbol for x in u][:1] == ["ZZZ"] and u[0].kind == "equity"
    with pytest.raises(FileNotFoundError):
        UV.load_universe(csv_path=tmp_path / "absent.csv", overlap_path=tmp_path / "absent.json")


def test_csv_round_trip_and_validation(tmp_path: Path) -> None:
    u = UV.load_universe()
    path = UV.write_universe_csv(u, tmp_path / "u.csv")
    assert UV.read_universe_csv(path) == u
    path.write_text(path.read_text().replace(",equity,", ",bond,", 1))
    with pytest.raises(ValueError):
        UV.read_universe_csv(path)
