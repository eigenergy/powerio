import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from benchmark import (
    compare,
    compare_admittance,
    compare_target_and_return,
    json_differences,
    report_changes,
)
from solvers import ROOT, powsybl, powsybl_run


def solution(voltage, entries, *, base=100, branches=None):
    return {
        "status": "solved", "solver": "test solver", "units": "pu", "voltage": voltage,
        "one_island": True, "branch_power": branches or [],
        "admittance": {"basis": "network-pu", "labels": list(voltage), "entries": entries, "base_mva": base},
    }


class Comparisons(unittest.TestCase):
    def setUp(self):
        self.original = solution({"1": [1, 0], "2": [0.99, -1]}, [[0, 0, 2, 0], [1, 1, 1, 0]],
                                 branches=[["1", "2", 2, 1, -1.9, -0.9]])

    def test_matrix_norm_alignment_and_mva_base(self):
        target = solution({"2": [0.99, 4], "1": [1, 5]}, [[1, 1, 20, 0], [0, 0, 10, 0]], base=10,
                          branches=[["2", "1", -1.9, -0.9, 2, 1]])
        result = compare(self.original, target)
        self.assertEqual(result["status"], "agree")
        self.assertEqual(result["metrics"]["admittance_relative_2_norm"]["relative_error"], 0)

    def test_operator_norm_and_midway_error(self):
        converted = solution({"1": [1, 0], "2": [0.98, -2]}, [[0, 0, 2.2, 0], [1, 1, 1.2, 0]])
        direct = compare(self.original, converted)
        returned = compare(self.original, self.original)
        midway = compare_target_and_return({"direct": direct, "round_trip": returned}, converted, self.original)
        self.assertEqual(direct["status"], "different")
        self.assertEqual(returned["status"], "agree")
        self.assertEqual(midway["status"], "different")
        self.assertAlmostEqual(direct["metrics"]["admittance_relative_2_norm"]["relative_error"], 0.1)

    def test_missing_buses_and_parallel_branches_cannot_pass(self):
        wrong = solution({"1": [1, 0], "3": [0.99, -1]}, [[0, 0, 2, 0], [1, 1, 1, 0]])
        self.assertEqual(compare(self.original, wrong)["status"], "not_comparable")
        duplicate = {**self.original, "branch_power": self.original["branch_power"] * 2}
        self.assertEqual(compare(self.original, duplicate)["status"], "partial")

    def test_matches_converted_to_returned_through_original_labels(self):
        converted = solution({"A": [1, 0], "B": [0.99, -1]}, [[0, 0, 2, 0], [1, 1, 1, 0]],
                             branches=[["A", "B", 2, 1, -1.9, -0.9]])
        pair = {"direct": {"matched_labels": {"1": "A", "2": "B"}},
                "round_trip": {"matched_labels": {"1": "1", "2": "2"}}}
        result = compare_target_and_return(pair, converted, self.original)
        self.assertEqual(result["status"], "agree")
        self.assertEqual(result["matched_labels"], {"A": "1", "B": "2"})

    def test_writer_key_permutation_precedes_identical_labels(self):
        with TemporaryDirectory() as directory:
            ir, mapping = (Path(directory) / name for name in ("source.json", "map.json"))
            buses = [{"id": 1, "uid": "a"}, {"id": 2, "uid": "b"}]
            ir.write_text(json.dumps({"value": {"type": "balanced", "data": {"buses": buses}}}))
            mapping.write_text(json.dumps({"bus": {"a": {"key": "2"}, "b": {"key": "1"}}}))
            swapped = solution({"2": [1, 0], "1": [0.99, -1]}, [[0, 0, 2, 0], [1, 1, 1, 0]],
                               branches=[["2", "1", 2, 1, -1.9, -0.9]])
            self.assertEqual(compare(self.original, swapped, ir, mapping)["status"], "agree")
            saved = {"type": "powerio.AcOpfSolution", "data": {"instance": {"network": {"buses": buses}}}}
            ir.write_text(json.dumps({"value": saved}))
            self.assertEqual(compare(self.original, swapped, ir, mapping)["status"], "agree")
            mapping.write_text(json.dumps({"bus": {"a": {"key": "2"}, "b": {"key": "2"}}}))
            self.assertEqual(compare(self.original, swapped, ir, mapping)["status"], "not_comparable")

    def test_pypsa_mixed_names_precede_positional_ids(self):
        with TemporaryDirectory() as tmp:
            ir, writer = Path(tmp) / "original", Path(tmp) / "map"
            buses = [{"id": i, "uid": str(i), "name": label} for i, label in enumerate(("2", "1", "A"), 1)]
            ir.write_text(json.dumps({"value": {"type": "balanced", "data": {"buses": buses}}}))
            writer.write_text(json.dumps({"bus": {str(i): {"key": str(i)} for i in range(1, 4)}}))
            source = solution({"2": [1, 0], "1": [0.99, -1], "A": [0.98, -2]}, [])
            source["bus_labels_are_names"] = True
            output = solution({"1": [1, 0], "2": [0.99, -1], "3": [0.98, -2]}, [])
            comparison = compare(source, output, ir, writer)
            self.assertEqual(comparison["matched_labels"], {"2": "1", "1": "2", "A": "3"})
            self.assertEqual(comparison["metrics"]["voltage_pu"]["status"], "agree")
            self.assertEqual(compare(source, source, ir)["matched_labels"], {"2": "2", "1": "1", "A": "A"})

    def test_ucte_return_uses_intermediate_uids_and_rejects_ambiguous_codes(self):
        from benchmark import ucte_pairing

        with TemporaryDirectory() as tmp:
            ir, intermediate, writer = (Path(tmp) / name for name in ("original", "ucte", "map"))

            def write(path, buses):
                path.write_text(json.dumps({"value": {"data": {"buses": buses}}}))

            write(ir, [{"id": 1, "uid": "a"}, {"id": 2, "uid": "b"}])
            buses = [{"id": 1, "uid": "x", "name": "A0000211"}, {"id": 2, "uid": "y", "name": "A0000111"}]
            write(intermediate, buses)
            writer.write_text(json.dumps({"bus": {"x": {"key": "1"}, "y": {"key": "2"}}}))
            direct = solution({"A0000211": [0.99, -1], "A0000111": [1, 0]}, [])
            returned = solution({"1": [0.99, -1], "2": [1, 0]}, [])
            a = ucte_pairing(self.original, direct, ir, intermediate)
            b = ucte_pairing(self.original, returned, ir, intermediate, writer)
            self.assertEqual(a, {"2": "A0000211", "1": "A0000111"})
            self.assertEqual(b, {"2": "1", "1": "2"})
            self.assertEqual(ucte_pairing(direct, returned, intermediate, intermediate, writer),
                             {"A0000211": "1", "A0000111": "2"})
            self.assertEqual(compare(self.original, returned, pairing=b)["metrics"]["voltage_pu"]["status"], "agree")
            buses[1]["name"] = buses[0]["name"]
            write(intermediate, buses)
            invalid = ucte_pairing(self.original, returned, ir, intermediate, writer)
            self.assertEqual(compare(self.original, returned, pairing=invalid)["status"], "not_comparable")

    def test_changed_readback_evidence_even_when_both_statuses_are_different(self):
        from benchmark import measured_differences

        def report(paths):
            check = {"status": "different", "independent_readers": True,
                     "metrics": {"voltage_pu": {"status": "different"}}}
            cell = dict.fromkeys(("direct", "round_trip", "target_vs_return"), check)
            for leg, fields in (("target", ["/b"]), ("returned", paths)):
                cell[f"check_{leg}_data"] = {"status": "different", "changed_field_count": len(fields),
                                             "changed_fields": fields, "diagnostics": [{"code": leg}]}
            case = {"input": {}, "source": {}, "conversions": {"matpower": cell}}
            return {"git_revision": "test", "solvers": [], "tolerances": {}, "cases": {"test": case}}

        current = report(["/x"])
        changes = report_changes(report(["/r"]), current)["changes"]
        self.assertEqual(len(changes), 1)
        self.assertEqual(changes[0]["after"], {"count": 1, "fields": ["/x"]})
        self.assertFalse(changes[0]["coverage_reduced"])
        evidence = {item["comparison"]: item for item in measured_differences(current)}
        self.assertEqual(evidence["direct"]["diagnostic_codes"], ["target"])
        self.assertEqual(evidence["round_trip"]["changed_fields"], ["/x"])
        self.assertIn("returned", evidence["round_trip"]["diagnostic_codes"])
        self.assertEqual(evidence["target_vs_return"]["changed_fields"], ["/b", "/x"])
        self.assertEqual(len(evidence["target_vs_return"]["changed_fields_by_readback"]), 2)

    def test_pandapower_source_indices_are_not_ir_bus_ids(self):
        with TemporaryDirectory() as directory:
            ir = Path(directory) / "source.json"
            buses = [{"id": 1, "uid": "a"}, {"id": 2, "uid": "b"}]
            ir.write_text(json.dumps({"value": {"type": "balanced", "data": {"buses": buses}}}))
            source = solution({"0": [1, 0], "1": [0.99, -1]}, [[0, 0, 2, 0], [1, 1, 1, 0]],
                              branches=[["0", "1", 2, 1, -1.9, -0.9]])
            source["powerio_bus_ids"] = {"0": "1", "1": "2"}
            direct = compare(source, self.original, ir)
            self.assertEqual(direct["matched_labels"], {"0": "1", "1": "2"})
            self.assertEqual(direct["status"], "agree")
            self.assertEqual(compare(source, source, ir)["status"], "agree")

    def test_lost_nominal_samples_reduce_coverage_even_if_schedules_agree(self):
        def report(samples):
            result = {"status": "agree", "metrics": {"schedule_samples": {"status": "agree", "samples": samples}}}
            cell = {"direct": result}
            case = {"input": {}, "source": {}, "conversions": {"bmopf-json": cell}}
            return {"git_revision": "test", "solvers": [], "tolerances": {}, "cases": {"test": case}}

        changes = report_changes(report(30), report(0))["changes"]
        self.assertEqual(len(changes), 1)
        self.assertTrue(changes[0]["coverage_reduced"])
        self.assertEqual(changes[0]["before"], ("agree", None, 30))
        self.assertEqual(changes[0]["after"], ("agree", None, 0))

    def test_zero_reference_admittance_has_no_relative_error(self):
        empty = solution({"1": [1, 0]}, [])
        self.assertEqual(compare_admittance(empty, empty, {"1": "1"})["status"], "not_comparable")

    def test_identifies_changed_fields_in_new_files(self):
        self.assertEqual(list(json_differences({"a/b": 1}, {"a/b": 2})), ["/a~1b"])
        self.assertEqual(list(json_differences({"bus": [{"gs": 1}]}, {"bus": [{"gs": 2}]})), ["/bus/0/gs"])

    def test_identifies_coverage_loss_separately_from_failed_checks(self):
        case = {"source": {"format": "matpower"}, "input": {"status": "ok"}}
        base = {"git_revision": "before", "tolerances": {}, "solvers": []}
        before = {"status": "agree", "nodes_compared": 14,
                  "metrics": {"voltage_pu": {"status": "agree", "maximum_difference": 0}}}
        after = {"status": "different", "nodes_compared": 12,
                 "metrics": {"voltage_pu": {"status": "different", "maximum_difference": 0.1}}}
        old, new = ({**base, "cases": {"case14": {**case, "conversions": {"xiidm": {"direct": result}}}}}
                    for result in (before, after))
        checks = {change["metric"]: change for change in report_changes(old, new)["changes"]}
        self.assertFalse(checks["overall"]["coverage_reduced"])
        self.assertTrue(checks["voltage_pu"]["coverage_reduced"])
        before["metrics"]["voltage_pu"] = {"status": "unavailable"}
        checks = {change["metric"]: change for change in report_changes(old, new)["changes"]}
        self.assertFalse(checks["voltage_pu"]["coverage_reduced"])

    def test_matching_a_subset_cannot_pass_the_whole_case(self):
        result = compare(self.original, self.original, pairing={"1": "1"})
        self.assertEqual(result["status"], "partial")
        self.assertEqual(result["unmatched_output_nodes"], ["2"])


class PowsyblAdmittance(unittest.TestCase):
    def test_recovers_when_one_island_dump_is_missing(self):
        def drop_one_dump(pp, network):
            results, models = powsybl_run(pp, network)
            return results, models[:1] if len(results) > 1 else models

        with patch("solvers.powsybl_run", side_effect=drop_one_dump):
            result = powsybl(ROOT / "tests/data/psse/case14_v35.raw")

        self.assertEqual(set(result["admittance"]["labels"]), {f"B{i}" for i in range(1, 15)})
        self.assertEqual(result["admittance"]["branch_stamps_checked_against_solved_flows"], 17)

    def test_keeps_power_flow_results_if_diagnostic_recovery_fails(self):
        from pypowsybl import PyPowsyblError

        with patch("solvers.powsybl_island_models", side_effect=PyPowsyblError("could not export the island")):
            result = powsybl(ROOT / "tests/data/psse/case14_v35.raw")

        self.assertEqual(len(result["voltage"]), 14)
        self.assertNotIn("admittance", result)
        self.assertEqual(result["admittance_detail"], "could not export the island")


class ReferenceChecks(unittest.TestCase):
    def test_parallel_exclusions_are_separate_from_incomplete_coverage(self):
        from benchmark import compare_branch_powers

        pairing = {str(i): str(i) for i in range(1, 4)}
        rows = [["1", "2", 2, 1, -2, -1], ["2", "1", 4, 3, -4, -3], ["2", "3", 1, 0, -1, 0]]

        def check(other):
            return compare_branch_powers({"branch_power": rows}, {"branch_power": other}, pairing)["branch_active_MW"]

        metric = check(rows[::-1])
        self.assertEqual(metric["status"], "agree")
        self.assertEqual(metric["branches_compared"], 1)
        self.assertEqual(metric["excluded_parallel_pairs"], [{"endpoints": ("1", "2"), "original": 2, "output": 2}])
        self.assertEqual(check(rows[1:])["status"], "partial")
        self.assertEqual(check(rows + [["2", "4", 0, 0, 0, 0]])["status"], "partial")
        self.assertEqual(check(rows[:2])["status"], "unavailable")

    def test_reference_rejects_measured_regressions_and_incomplete_alignment(self):
        from check_coverage import reference_failures

        metric = {"status": "agree", "relative_error": 1e-16, "order": 14}
        result = {"metrics": {"admittance_relative_2_norm": metric},
                  "original_nodes": 14, "output_nodes": 14, "nodes_compared": 14}

        def failures():
            return list(reference_failures(result, "case14", 14, metric_names))

        metric_names = ["admittance_relative_2_norm"]
        self.assertFalse(failures())
        for error in (0.05, -1, float("nan"), float("inf"), None):
            metric["relative_error"] = error
            self.assertTrue(failures())
        metric.update(relative_error=0, status="different")
        self.assertTrue(failures())
        metric["status"] = "agree"
        result["nodes_compared"] = 13
        self.assertTrue(failures())

    def test_renamed_profiles_compare_the_samples_at_each_load(self):
        from solvers import nominal_snapshot

        def snapshot(name, q):
            doc = {
                "IdentifiedObject.name": name,
                "BasicIntervalSchedule.value1Unit": "UnitSymbol.none",
                "BasicIntervalSchedule.value2Unit": "UnitSymbol.none",
                "EnergyConsumerSchedule.timeStep": 60,
                "EnergyConsumerSchedule.RegularTimePoints": [
                    {"RegularTimePoint.sequenceNumber": 1, "RegularTimePoint.value1": 1, "RegularTimePoint.value2": q}
                ],
            }
            item = {"name": name, "class": "EnergyConsumerSchedule", "props": [["ravens_json", json.dumps(doc)]]}
            load = {"name": "l", "p_nom": [2], "q_nom": [1], "extras": {"daily": name}}
            return nominal_snapshot({"untyped": [item], "loads": [load]})

        self.assertEqual(snapshot("original", 1), snapshot("regenerated", 1))
        old, changed = snapshot("original", 1), snapshot("regenerated", 0.9)
        self.assertEqual(old[0], changed[0])
        self.assertNotEqual(old[1], changed[1])

    def test_power_systems_return_reuses_numbers_but_preserves_names(self):
        from benchmark import named_pairing

        with TemporaryDirectory() as tmp:
            original, returned = Path(tmp) / "original", Path(tmp) / "returned"

            def write(path, buses):
                path.write_text(json.dumps({"value": {"data": {"buses": buses}}}))

            write(original, [{"id": 2, "name": "b"}, {"id": 1, "name": "a"}])
            write(returned, [{"id": 1, "name": "code", "extras": {"ucte_geographical_name": "b"}},
                             {"id": 2, "name": "a"}])
            self.assertEqual(named_pairing(original, returned), {"2": "1", "1": "2"})
            write(returned, [{"id": 1, "name": "a"}, {"id": 2, "name": "a"}])
            self.assertIsNone(named_pairing(original, returned))

    def test_static_projection_compares_voltages_and_reports_lost_profile(self):
        from solvers import nominal_snapshot

        load = {"name": "l", "p_nom": [2], "q_nom": [1], "extras": {}}
        _, static = nominal_snapshot({"untyped": [], "loads": [load]})
        original = solution({"1": [1, 0]}, [[0, 0, 1, 0]])
        original["nominal_profiles"] = {"l": ([60], [1], [1])}
        result = compare(original, {**original, "nominal_profiles": static})
        self.assertEqual(result["metrics"]["voltage_pu"]["status"], "agree")
        self.assertEqual(result["metrics"]["schedule_samples"]["status"], "different")

    def test_nominal_snapshot_preserves_input_and_validates_references(self):
        from solvers import nominal_snapshot

        load = {"name": "l", "p_nom": [1], "q_nom": [2], "extras": {"time_series": {"p_nom": "a", "q_nom": "b"}}}
        profiles = [{"class": "time_series", "name": name, "props": [[None, raw]]} for name, raw in
                    (("a", '{"time":[1,2],"values":[0.1,0.2]}'), ("b", '{"time":[1,2],"values":[0.3,0.4]}'))]
        network = {"loads": [load], "untyped": profiles}
        snapshot, samples = nominal_snapshot(network)
        self.assertEqual(snapshot["loads"][0]["extras"], {})
        self.assertEqual(samples["l"], ([1, 2], [0.1, 0.2], [0.3, 0.4]))
        self.assertEqual(len(network["untyped"]), 2)
        for bad in (profiles[:1], profiles * 2, profiles + [{"class": "regcontrol", "name": "c"}]):
            with self.assertRaises(ValueError):
                nominal_snapshot({**network, "untyped": bad})
        profiles[0]["props"][0][1] = '{"time":[1,1],"values":[0.1,0.2]}'
        with self.assertRaises(ValueError):
            nominal_snapshot(network)


if __name__ == "__main__":
    unittest.main()
