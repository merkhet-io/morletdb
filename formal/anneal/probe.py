"""Record capture compatibility; these exploratory runs do not establish proofs."""
import json
from pathlib import Path
import subprocess
import sys

here = Path(__file__).resolve().parent
destination = Path(sys.argv[1]).resolve()
destination.mkdir(parents=True, exist_ok=False)
summary = []
for name, checked in [
    ("zigzag", True), ("unzigzag", True),
    ("ordered_bits", False), ("float_from_ordered", False),
    ("predict", False), ("get_varint", False),
    ("g21::precision_for", False),
]:
    label = name.replace("::", "-") + ("-checked" if checked else "")
    request = json.loads((here / "zigzag.json").read_text())
    request["compilation"]["source_root"] = str(here.parents[1] / "crates/grizzbit/src")
    request["compilation"]["overflow_checks"] = checked
    request["scope"]["roots"] = [name]
    request["proof"]["source_root"] = str(here)
    request_path = destination / f"{label}-request.json"
    request_path.write_text(json.dumps(request, indent=2) + "\n")
    receipt = destination / f"{label}-receipt.json"
    result = subprocess.run([
        "cargo", "anneal", "verify", "--request", str(request_path),
        "--artifacts", str(destination / label), "--receipt-out", str(receipt),
        "--lean-memory-mb", "4096",
    ], capture_output=True, text=True)
    (destination / f"{label}.log").write_text(result.stdout + result.stderr)
    data = json.loads(receipt.read_text()) if receipt.exists() else {}
    summary.append({"unit": label, "exit_code": result.returncode,
                    "status": data.get("status"), "phase": data.get("phase"),
                    "detail": data.get("detail"),
                    "capture_exists": (destination / label / "capture/capture.json").exists()})
    print(json.dumps(summary[-1]), flush=True)
(destination / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
