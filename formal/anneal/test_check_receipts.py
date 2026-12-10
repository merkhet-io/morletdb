"""Receipt admission regressions; synthetic receipts are not verification evidence."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

from check_receipts import HERE, SOURCE_FILES, check_unit, digest


class ReceiptGateTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.here = base / "repo/formal/anneal"
        self.sources = base / "repo/crates/grizzbit/src"
        self.results = base / "results"
        for path in [self.here, self.sources, self.results / "zigzag"]:
            path.mkdir(parents=True)
        for name in SOURCE_FILES:
            (self.sources / name).write_text(f"// test input {name}\n")
        for name in ["Spec.lean", "Proof.lean", "zigzag.json"]:
            (self.here / name).write_bytes((HERE / name).read_bytes())
        self.request = json.loads((self.here / "zigzag.json").read_text())
        staged = copy.deepcopy(self.request)
        del staged["compilation"]["overflow_checks"]
        staged["compilation"].update(crate_type="lib", panic="unwind", cfg=[], env={})
        staged["proof"].update(specification="Spec.specs", theorem="Proof.verify",
                               specification_module=None, theorem_module=None)
        self.staged = self.results / "zigzag/request.json"
        self.staged.write_text(json.dumps(staged))
        self.receipt = {
            "schema_version": 3, "status": "selected_unit_verified",
            "scope": {"kind": "selected_unit", "roots": ["zigzag"]},
            "selected": [{"path": "zigzag"}], "taint_reasons": [],
            "spec_warnings": [], "elaboration_sandbox": "linux_landlock_seccomp",
            "request_sha256": digest(self.staged),
            "sources": [{"relative_path": name, "sha256": digest(self.sources / name)}
                        for name in SOURCE_FILES],
            "audit": {"axioms": ["propext"], "exactType": True, "sources": [
                {"module": module, "role": role,
                 "sourceSha256": digest(self.here / f"{module}.lean")}
                for module, role in [("Spec", "specification"), ("Proof", "proof")]
            ]},
        }

    def check(self):
        (self.results / "zigzag.json").write_text(json.dumps(self.receipt))
        check_unit(self.results, "zigzag", "zigzag", self.here)

    def test_matching_inputs(self):
        self.check()

    def test_redirected_repository_request(self):
        for section in ["compilation", "proof"]:
            with self.subTest(section=section):
                request = copy.deepcopy(self.request)
                request[section]["source_root"] = "../../alternate"
                (self.here / "zigzag.json").write_text(json.dumps(request))
                with self.assertRaisesRegex(ValueError, "repository request"):
                    self.check()

    def test_redirected_captured_request_with_matching_digest(self):
        request = json.loads(self.staged.read_text())
        request["compilation"]["source_root"] = "../../alternate"
        self.staged.write_text(json.dumps(request))
        self.receipt["request_sha256"] = digest(self.staged)
        with self.assertRaisesRegex(ValueError, "captured request"):
            self.check()

    def test_stale_rust(self):
        (self.sources / "lib.rs").write_text("// changed production Rust\n")
        with self.assertRaisesRegex(ValueError, "Rust inputs"):
            self.check()

    def test_stale_lean(self):
        for name in ["Spec.lean", "Proof.lean"]:
            with self.subTest(name=name):
                path = self.here / name
                original = path.read_bytes()
                path.write_bytes(original + b"\n-- changed\n")
                try:
                    with self.assertRaisesRegex(ValueError, "Lean inputs"):
                        self.check()
                finally:
                    path.write_bytes(original)

    def test_missing_source_digest(self):
        self.receipt["sources"].pop()
        with self.assertRaisesRegex(ValueError, "Rust inputs"):
            self.check()

    def test_receipt_rejections(self):
        for field, value in [("status", "proof_failed"),
                             ("taint_reasons", ["unsandboxed"]),
                             ("spec_warnings", ["warning"]),
                             ("scope", {"kind": "crate"}),
                             ("request_sha256", "0" * 64),
                             ("elaboration_sandbox", "unknown"),
                             ("schema_version", 2),
                             ("selected", [{"path": "different_root"}])]:
            with self.subTest(field=field):
                original = self.receipt[field]
                self.receipt[field] = value
                try:
                    with self.assertRaises(ValueError):
                        self.check()
                finally:
                    self.receipt[field] = original

    def test_audit_rejections(self):
        for field, value in [("axioms", ["propext", "sorryAx"]),
                             ("exactType", False)]:
            with self.subTest(field=field):
                original = self.receipt["audit"][field]
                self.receipt["audit"][field] = value
                try:
                    with self.assertRaises(ValueError):
                        self.check()
                finally:
                    self.receipt["audit"][field] = original


if __name__ == "__main__":
    unittest.main()
