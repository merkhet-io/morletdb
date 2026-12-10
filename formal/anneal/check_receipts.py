"""Fail closed unless every required unit has a clean, correctly scoped receipt."""
import json
from pathlib import Path
import sys

directory = Path(sys.argv[1])
for unit, root in [("zigzag", "zigzag"), ("unzigzag", "unzigzag"),
                   ("precision_for", "g21::precision_for")]:
    receipt = json.loads((directory / f"{unit}.json").read_text())
    checks = {
        "schema": receipt.get("schema_version") == 3,
        "verdict": receipt.get("status") == "selected_unit_verified",
        "scope": receipt.get("scope") == {"kind": "selected_unit", "roots": [root]},
        "selected": [item["path"] for item in receipt.get("selected", [])] == [root],
        "taint": receipt.get("taint_reasons") == [],
        "warnings": receipt.get("spec_warnings") == [],
        "axioms": receipt.get("audit", {}).get("axioms") == ["propext"],
        "claim": receipt.get("audit", {}).get("exactType") is True,
        "sandbox": receipt.get("elaboration_sandbox") in
                   ["linux_bwrap", "linux_landlock_seccomp"],
    }
    failed = [name for name, valid in checks.items() if not valid]
    if failed:
        raise SystemExit(f"{unit}: invalid receipt: {', '.join(failed)}")
    print(f"{unit}: clean selected-unit receipt", flush=True)
