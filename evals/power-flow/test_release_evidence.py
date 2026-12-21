"""Release evidence must distinguish absent checks from electrical agreement."""

import copy
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from benchmark import TOLERANCE, coverage, fixed_tap_controls, scorecard, seed_checks, vendor_line_order
from check_coverage import YBUS, fixed_tap_failures, lost_stages, regressions
from native_fidelity import fixture, verify_fixtures


def comparison(voltage, admittance):
    def metric(name, value, **fields):
        limit = TOLERANCE[name]
        return {"status": "agree" if value <= limit else "different", "tolerance": limit, **fields}

    return {
        "independent_readers": True,
        "original_nodes": 41, "output_nodes": 41, "nodes_compared": 41,
        "metrics": {
            "voltage_V": metric("voltage_V", voltage, maximum_difference=voltage),
            YBUS: metric(YBUS, admittance, relative_error=admittance, order=41),
            "angle_deg": metric("angle_deg", 1.57e-7, maximum_difference=1.57e-7),
            **{key: metric(key, 1e-9, maximum_difference=1e-9, branches_compared=38)
               for key in ("branch_active_MW", "branch_reactive_Mvar")},
        },
    }


class WrittenTaps(unittest.TestCase):
    def setUp(self):
        self.pair = {
            "fixed_taps": comparison(0.0001, 0),
            "direct": comparison(137.6305894, 1.29e-5),
            "round_trip": {}, "target_vs_return": {},
            "write_target": {"diagnostics": [
                {"code": "EMIT.DSS.RECORD_DROPPED", "message": f"regcontrol Reg{i}: omitted"}
                for i in range(1, 4)
            ]},
        }
        reordered = comparison(0.0, 0.0)
        reordered["metrics"]["angle_deg"].update(status="agree", maximum_difference=0.0)
        self.pair["line_order_control"] = reordered
        self.case = {
            "input": {"status": "ok"}, "original_solution": {"status": "solved"},
            "conversions": {"dss": self.pair},
            "deliberate_error": {"detected": True, "comparison": comparison(100, 0.1)},
        }
        self.cases = {"opendss-ieee13": self.case}

    def test_control_changes_only_the_vendor_tap_before_solving(self):
        verify_fixtures()
        with TemporaryDirectory() as directory:
            original = fixture("ieee13")
            fixed, wrong = fixed_tap_controls(original, Path(directory) / "fixed")
            self.assertEqual(fixed.read_text().replace("Set ControlMode=Off\nSolve", "Solve"),
                             original.read_text())
            self.assertEqual(wrong.read_text().replace("Edit Transformer.Reg1 wdg=2 tap=1.05\n", ""),
                             fixed.read_text())
            self.assertNotEqual(wrong.read_text(), fixed.read_text())

    def test_order_control_preserves_every_statement_and_never_changes_the_score(self):
        with TemporaryDirectory() as directory:
            deck = Path(directory) / "network.dss"
            wires = [f"New Line.{i} length={i}" for i in range(1, 13)]
            lines = ["Clear", *wires, "New Capacitor.1", "Solve"]
            deck.write_text("\n".join(lines) + "\n")
            control = vendor_line_order(deck)
            self.assertEqual(deck.read_text().splitlines(), lines)
            self.assertEqual(control.read_text().splitlines(), ["Clear", "New Capacitor.1", *wires, "Solve"])
        self.pair["line_order_control"]["metrics"]["angle_deg"]["maximum_difference"] = 1.0
        self.assertTrue(list(fixed_tap_failures(self.case)))
        self.assertIn("4/5", "\n".join(scorecard(self.cases)))

    def test_snapshot_and_regulated_results_are_not_interchangeable(self):
        self.assertFalse(list(fixed_tap_failures(self.case)))
        self.assertEqual(coverage(self.cases)["voltages"], 1)
        self.assertEqual(coverage(self.cases)["independent"], 1)
        self.assertIn("137.6306 V", "\n".join(scorecard(self.cases)))
        self.pair["fixed_taps"] = self.pair["direct"]
        self.assertEqual(len(list(fixed_tap_failures(self.case))), 2)

    def test_missing_metrics_keep_their_denominator(self):
        del self.pair["fixed_taps"]
        checks = list(seed_checks(self.cases))
        self.assertEqual(len(checks), 5)
        self.assertTrue(all(c["status"] == "unavailable" for c in checks))
        self.assertIn("0/5", "\n".join(scorecard(self.cases)))
        self.assertTrue(list(fixed_tap_failures(self.case)))

    def test_snapshot_keeps_the_angle_failure_visible_and_counts_branches(self):
        summary = "\n".join(scorecard(self.cases))
        self.assertIn("4/5", summary)
        self.assertIn("5/5", summary)
        self.assertIn("angle_deg 1.57e-07", summary)
        for key, field, value in (("angle_deg", "status", "agree"),
                                  ("angle_deg", "maximum_difference", 2e-7),
                                  ("branch_active_MW", "branches_compared", 37),
                                  ("branch_reactive_Mvar", "status", "different")):
            case = copy.deepcopy(self.case)
            case["conversions"]["dss"]["fixed_taps"]["metrics"][key][field] = value
            self.assertTrue(list(fixed_tap_failures(case)))

    def test_no_silent_regressions_in_controlled_comparison_or_reader(self):
        for key, field, value in (("fixed_taps", "independent_readers", False),
                                  ("direct", "nodes_compared", 40),
                                  ("write_target", "diagnostics", [])):
            case = copy.deepcopy(self.case)
            case["conversions"]["dss"][key][field] = value
            self.assertTrue(list(fixed_tap_failures(case)))
        self.pair["direct"]["metrics"]["voltage_V"]["maximum_difference"] = 138
        self.assertTrue(list(fixed_tap_failures(self.case)))

    def test_error_detection_needs_two_real_measurements(self):
        self.case["deliberate_error"]["comparison"] = comparison(1, 0)
        self.assertTrue(list(fixed_tap_failures(self.case)))
        self.case["deliberate_error"]["comparison"] = comparison(float("nan"), 1)
        self.assertTrue(list(fixed_tap_failures(self.case)))


class NonRegression(unittest.TestCase):
    def test_conversion_steps_remain_required_when_neither_solver_succeeded(self):
        ok = {"status": "ok"}
        pair = {"direct": {"status": "solve_failed"}, "write_target": ok, "write_source_format": ok}
        original = {"read_original": ok, "conversions": {"psse": pair}}
        self.assertFalse(list(lost_stages("sample", original, original)))
        for stage in ("write_target", "write_source_format"):
            new = copy.deepcopy(original)
            new["conversions"]["psse"][stage] = {"status": "conversion_failed"}
            self.assertEqual(list(lost_stages("sample", original, new)), [f"sample/psse lost {stage}"])
        self.assertEqual(list(lost_stages("sample", original, {"conversions": {}})),
                         ["sample lost read_original", "sample/psse disappeared"])

    def test_losses_cannot_be_offset_by_improvements_elsewhere(self):
        base = {"input": "case", "output_format": "matpower", "comparison": "direct", "metric": "voltage_pu"}
        changes = [
            (None, ["agree", 0, 4], False),
            (["different", 0.1, 5], ["different", 0.10000005, 5], False),
            (["different", 0.1, 5], ["different", 0.12, 5], False),
            (["agree", 0, 4], ["different", 1e-5, 4], False),
            (["agree", 0, 4], ["agree", 0, 3], True),
            (["agree", 0, 4], ["agree", 0, None], False),
            (["agree", 0, 4], ["agree", None, 4], False),
            ("agree", "not_applicable", True),
        ]
        failed = list(regressions({"changes": [dict(base, before=a, after=b, coverage_reduced=c)
                                                for a, b, c in changes]}))
        self.assertEqual(len(failed), 6)
        self.assertTrue(all("case/matpower/direct/voltage_pu" in line for line in failed))
