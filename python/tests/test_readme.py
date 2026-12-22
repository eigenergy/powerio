"""Run the Python example shared by the README and the book against this wheel."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run_example(tmp_path, name):
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    block = readme.split(f"<!-- ANCHOR: {name} -->", 1)[1].split(
        f"<!-- ANCHOR_END: {name} -->", 1
    )[0]
    code = block.split("```python\n", 1)[1].split("```", 1)[0]
    return subprocess.run(
        [sys.executable, "-I", "-c", code],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=True,
    )


def test_quickstart_needs_no_case_files(tmp_path):
    result = run_example(tmp_path, "quickstart")
    assert result.stdout.splitlines()[-1] == "2 buses"


def test_case9_replays_original_and_emits_raw(tmp_path):
    source = (ROOT / "tests/data/case9.m").read_bytes()
    (tmp_path / "case9.m").write_bytes(source)
    result = run_example(tmp_path, "case9-python")
    assert (tmp_path / "copy.m").read_bytes() == source
    assert "100" in result.stdout
