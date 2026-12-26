"""Exercise the comparison gate independently of the native CI machines."""
import contextlib
import io
import unittest

from compare import CASES, TARGETS, compare, fixture_id


class Comparison(unittest.TestCase):
    def setUp(self):
        self.data = {host: {"compiler": "test", "fixture": fixture_id()} for host in TARGETS}
        for host in TARGETS:
            for target in TARGETS:
                self.data[host][target] = {
                    case: ["failed", [["E0308", 9]]] if "broken" in case else ["passed", []]
                    for case in CASES
                }

    def gate(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return compare(self.data)

    def test_matching_controls(self):
        self.assertFalse(self.gate())

    def test_false_pass_unchecked_and_wrong_location(self):
        for wrong in (["passed", []], ["unchecked", []], ["failed", [["E0308", 8]]]):
            self.data[TARGETS[1]][TARGETS[0]][CASES[-1]] = wrong
            self.assertTrue(self.gate())

    def test_unanimous_false_pass(self):
        for host in TARGETS:
            self.data[host][TARGETS[0]][CASES[-1]] = ["passed", []]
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
