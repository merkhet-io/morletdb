"""Require Anneal to reject division-by-zero mutations of both scalar transforms."""
import json
from pathlib import Path
import shutil
import subprocess
import sys

here = Path(__file__).resolve().parent
destination = Path(sys.argv[1]).resolve()
destination.mkdir(parents=True, exist_ok=False)
mutations = {
    "zigzag": ("((v << 1) ^ (v >> 63)) as u64", "(1 / v) as u64"),
    "unzigzag": ("((u >> 1) as i64) ^ -((u & 1) as i64)", "(1 / u) as i64"),
}
for name, (original, mutated) in mutations.items():
    request = json.loads((here / f"{name}.json").read_text())
    sources = destination / f"{name}-sources"
    shutil.copytree(here.parents[1] / "crates/grizzbit/src", sources)
    source = sources / "lib.rs"
    text = source.read_text()
    if text.count(original) != 1:
        raise SystemExit(f"{name}: update the mutation after reviewing the changed source")
    source.write_text(text.replace(original, mutated))
    request["compilation"]["source_root"] = str(sources)
    request["proof"]["source_root"] = str(here)
    request_path = destination / f"{name}-request.json"
    request_path.write_text(json.dumps(request, indent=2) + "\n")
    receipt = destination / f"{name}-receipt.json"
    result = subprocess.run([
        "cargo", "anneal", "verify", "--request", str(request_path),
        "--artifacts", str(destination / name), "--receipt-out", str(receipt),
        "--lean-memory-mb", "4096",
    ], capture_output=True, text=True)
    (destination / f"{name}.log").write_text(result.stdout + result.stderr)
    data = json.loads(receipt.read_text()) if receipt.exists() else {}
    detail = data.get("detail", "")
    if (result.returncode != 1 or data.get("status") != "proof_failed"
            or data.get("reason") or "Proof.lean" not in detail
            or any(term in detail.lower() for term in
                   ["heartbeat", "recursion", "memory", "timeout", "unknown identifier"])):
        raise SystemExit(f"{name}: expected proof rejection, got {data}\n{result.stderr}")
    print(f"{name}: division-by-zero mutant rejected by proof", flush=True)
