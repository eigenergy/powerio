"""Behavioral checks for the public dependency inventory."""

import runpy
import unittest
from pathlib import Path

inventory = runpy.run_path(
    str(Path(__file__).with_name("check-public-dependencies.py"))
)


def item(inner, crate=0):
    return {"crate_id": crate, "inner": inner, "docs": {"path": "unrelated", "id": 6}}


def signature(target):
    return {
        "function": {
            "sig": {"output": {"resolved_path": {"path": "Alias", "id": target}}}
        }
    }


class InventoryTests(unittest.TestCase):
    def setUp(self):
        self.document = {
            "includes_private": False,
            "format_version": 61,
            "index": {},
            "paths": {
                "1": {"path": ["external", "nested", "Type"], "crate_id": 1},
                "2": {"path": ["our_crate", "Inner"], "crate_id": 2},
                "3": {"path": ["core", "result", "Result"], "crate_id": 3},
                "4": {"path": ["local", "Value"], "crate_id": 0},
                "5": {"path": ["another", "Reexport"], "crate_id": 4},
                "6": {"path": ["unrelated", "Link"], "crate_id": 5},
            },
        }

    def collect(self):
        return inventory["dependencies"](self.document, {"our_crate"})

    def test_nested_type_and_reexport_use_defining_crate(self):
        self.document["index"] = {
            "11": item(signature(1)),
            "12": item({"use": {"id": 5, "is_glob": False}}),
        }
        self.assertEqual(
            self.collect(), {("external", "nested::Type"), ("another", "Reexport")}
        )

    def test_excludes_std_local_other_workspace_and_foreign_items(self):
        self.document["index"] = {
            "12": item(signature(2)),
            "13": item(signature(3)),
            "14": item(signature(4)),
            "15": item(signature(5), crate=2),
        }
        self.assertEqual(self.collect(), set())

    def test_implicit_impls_and_methods_do_not_leak(self):
        for synthetic, blanket in [(True, None), (False, {"generic": "T"})]:
            self.document["index"] = {
                "11": item(
                    {
                        "impl": {
                            "trait": {"path": "External", "id": 1},
                            "items": [12],
                            "blanket_impl": blanket,
                            "is_synthetic": synthetic,
                        }
                    }
                ),
                "12": item(signature(5)),
            }
            self.assertEqual(self.collect(), set())

    def test_unreviewed_schema_and_private_items_fail(self):
        for key, value in [("format_version", 999), ("includes_private", True)]:
            with self.subTest(key=key):
                before = self.document[key]
                self.document[key] = value
                with self.assertRaises(ValueError):
                    self.collect()
                self.document[key] = before


if __name__ == "__main__":
    unittest.main()
