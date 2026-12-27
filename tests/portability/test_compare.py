"""Exercise the comparison gate independently of the native CI machines."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

from compare import CASES, TARGETS, compare, compatibility_report, fixture_id


class Comparison(unittest.TestCase):
    def setUp(self):
        self.data = {host: {"compiler": "test", "fixture": fixture_id()} for host in TARGETS}
        for host in TARGETS:
            for target, line in zip(TARGETS, (13, 9, 11)):
                self.data[host][target] = {
                    case: ["failed", [["E0308", line]]] if "broken" in case else ["passed", []]
                    for case in CASES
                }

    def gate(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return compare(self.data)

    def test_matching_controls(self):
        self.assertFalse(self.gate())

    def test_machine_report_preserves_unchecked_and_missing_hosts(self):
        report = compatibility_report(self.data)
        self.assertTrue(report["passed"])
        self.assertEqual(len(report["rows"]), 9)
        self.data[TARGETS[1]][TARGETS[0]][CASES[0]] = ["unchecked", []]
        report = compatibility_report(self.data)
        self.assertFalse(report["passed"])
        self.assertEqual(report["rows"][0]["mismatches"], [TARGETS[1]])
        self.assertEqual(report["rows"][0]["cross"][TARGETS[1]], ["unchecked", []])
        del self.data[TARGETS[2]]
        with self.assertRaises(ValueError):
            compatibility_report(self.data)

    def test_json_and_summary_use_the_same_gate(self):
        with tempfile.TemporaryDirectory() as root, contextlib.redirect_stdout(io.StringIO()):
            output = Path(root) / "compatibility.json"
            for expected in (True, False):
                failed = compare(self.data, output)
                report = json.loads(output.read_text(encoding="utf8"))
                self.assertEqual(report["format"], 1)
                self.assertEqual(report["passed"], expected)
                self.assertEqual(failed, not expected)
                self.data[TARGETS[0]][TARGETS[0]][CASES[-1]] = ["passed", []]

    def test_false_pass_unchecked_and_wrong_location(self):
        for wrong in (["passed", []], ["unchecked", []], ["failed", [["E0308", 8]]]):
            self.data[TARGETS[1]][TARGETS[0]][CASES[-1]] = wrong
            self.assertTrue(self.gate())

    def test_unanimous_false_pass(self):
        for host in TARGETS:
            self.data[host][TARGETS[0]][CASES[-1]] = ["passed", []]
        self.assertTrue(self.gate())

    def test_unanimous_wrong_platform_line(self):
        for host in TARGETS:
            self.data[host][TARGETS[0]][CASES[-1]] = ["failed", [["E0308", 9]]]
        self.assertTrue(self.gate())

    def test_fixture_mismatch(self):
        self.data[TARGETS[0]]["fixture"] = "other"
        with self.assertRaises(ValueError):
            self.gate()

    def test_toolchain_mismatch(self):
        self.data[TARGETS[0]]["compiler"] = "other"
        with self.assertRaises(ValueError):
            self.gate()


if __name__ == "__main__":
    unittest.main()
