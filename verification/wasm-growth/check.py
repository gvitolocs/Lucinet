"""Check host growth and require real counterexamples for broken variants."""
import os
from pathlib import Path
import re
import subprocess
import tempfile

root = Path(__file__).resolve().parent
spec = (root / "Growth.tla").read_text()
condition = "IF ok /\\ m = target THEN generation[m] + 1"
assert spec.count(condition) == 1
cases = {
    "original": condition,
    "store-wide": "IF ok THEN generation[m] + 1",
    "skip-zero": "IF ok /\\ delta > 0 /\\ m = target THEN generation[m] + 1",
    "count-failure": "IF m = target THEN generation[m] + 1",
    "split-alias": "IF ok /\\ m = h THEN generation[m] + 1",
}
for label, replacement in cases.items():
    with tempfile.TemporaryDirectory() as tmp:
        print(f"Checking {label}", flush=True)
        Path(tmp, "Growth.tla").write_text(spec.replace(condition, replacement))
        result = subprocess.run(
            [os.getenv("TLAPP", "tlaplusplus"), "run-tla", "--module", "Growth.tla",
             "--config", str(root / "Growth.cfg"), "--workers", "2", "--skip-system-checks"],
            cwd=tmp, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180,
        )
        log = result.stdout
        print(log[-1300:], flush=True)
        if label != "original":
            print(label, "violation=true" in log, "BufferAgreement" in log)
        if label == "original":
            # Independent TLC baseline. Fail closed on partial or empty exploration.
            if (result.returncode or "violation=false" not in log or
                not re.search(r"\b2464 distinct states found 0 states left on queue", log.replace(",", ""))):
                raise SystemExit("Unexpected exploration result")
        elif "violation=true" not in log or "BufferAgreement" not in log:
            raise SystemExit(f"No BufferAgreement counterexample for {label}")
