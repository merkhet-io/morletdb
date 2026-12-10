"""Fail closed unless every required unit has a clean, correctly scoped receipt."""
import hashlib
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
UNITS = [("zigzag", "zigzag"), ("unzigzag", "unzigzag"),
         ("precision_for", "g21::precision_for")]
SOURCE_FILES = ["lib.rs", "g21.rs", "f32k.rs", "spike_f32.rs"]


def expected_request(root, *, staged=False):
    compilation = {
        "source_root": "../../crates/grizzbit/src", "crate_root": "lib.rs",
        "crate_name": "grizzbit", "edition": "2021",
        "target": "x86_64-unknown-linux-gnu", "source_files": SOURCE_FILES,
    }
    proof = {"source_root": ".", "sources": [
        {"module": "Spec", "path": "Spec.lean", "role": "specification"},
        {"module": "Proof", "path": "Proof.lean", "role": "proof"},
    ]}
    if staged:
        # Anneal alpha.17 serializes defaults and omits false overflow_checks.
        compilation.update(crate_type="lib", panic="unwind", cfg=[], env={})
        proof.update(specification="Spec.specs", theorem="Proof.verify",
                     specification_module=None, theorem_module=None)
    else:
        compilation["overflow_checks"] = False
    return {"schema_version": 1, "compilation": compilation,
            "scope": {"kind": "selected_unit", "roots": [root]}, "proof": proof}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_unit(directory, unit, root, here=HERE):
    receipt = json.loads((directory / f"{unit}.json").read_text())
    request = json.loads((here / f"{unit}.json").read_text())
    staged_path = directory / unit / "request.json"
    staged = json.loads(staged_path.read_text())
    source_root = here.parents[1] / "crates/grizzbit/src"
    sources = [{"relative_path": name, "sha256": digest(source_root / name)}
               for name in SOURCE_FILES]
    authored = [(item.get("module"), item.get("role"), item.get("sourceSha256"))
                for item in receipt.get("audit", {}).get("sources", [])
                if item.get("module") in ["Spec", "Proof"]]
    checks = {
        "repository request": request == expected_request(root),
        "captured request": staged == expected_request(root, staged=True),
        "request digest": receipt.get("request_sha256") == digest(staged_path),
        "Rust inputs": receipt.get("sources") == sources,
        "Lean inputs": sorted(authored) == sorted([
            ("Spec", "specification", digest(here / "Spec.lean")),
            ("Proof", "proof", digest(here / "Proof.lean")),
        ]),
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
        raise ValueError(f"{unit}: invalid receipt: {', '.join(failed)}")


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    for unit, root in UNITS:
        check_unit(directory, unit, root)
        print(f"{unit}: clean receipt bound to current repository inputs", flush=True)
