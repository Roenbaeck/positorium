import json
import tempfile
import unittest
from datetime import date, datetime, timezone
from decimal import Decimal
from pathlib import Path

import positorium


class PositoriumPythonTests(unittest.TestCase):
    def test_query_budgets_fail_without_fallback_and_reset_per_execution(self):
        with positorium.Database.memory() as database:
            database.execute("add role value;")
            script = (
                "search [{(?x, value)}, *, *] return ?x "
                "or add posit [{(+x, value)}, 1, '2024'];"
            )
            for limit in ({"max_work_units": 0}, {"max_memory_bytes": 1}):
                with self.assertRaises(positorium.ResourceLimitError):
                    database.execute(script, **limit)
                self.assertEqual(database.execute_one(
                    "search [{(*, value)}, ?v, *] return ?v;"
                ).row_count, 0)
            result = database.execute_one(script, max_work_units=1000, max_memory_bytes=65536)
            self.assertEqual(result.row_count, 1)

    def test_distribution_and_contract_versions_match(self):
        self.assertEqual(positorium.__version__, "0.4.0b11")
        self.assertEqual(positorium.RUST_PACKAGE_VERSION, "0.4.0-beta.11")
        self.assertEqual(positorium.PYTHON_INTERFACE_VERSION, 1)
        self.assertEqual(positorium.TRAQULA_VERSION, 1)
        self.assertEqual(positorium.TERRAIN_VERSION, 1)

    def test_memory_database_returns_lossless_structured_rows(self):
        with positorium.Database.memory() as database:
            result = database.execute(
                """
                add role name, score;
                add posit [{(+person, name)}, "Ada", '2024-01-01'],
                          [{(person, score)}, +0010.00, '2024-01-01'];
                search [{(?person, name)}, ?name, *],
                       [{(?person, score)}, ?score, *]
                return ?person, ?name, ?score;
                """,
                now=positorium.time("2025-01-01"),
            )

            self.assertEqual(result.python_interface_version, 1)
            self.assertEqual(result.traqula_version, 1)
            self.assertEqual(result.resolved_now, "2025-01-01")
            self.assertEqual(len(result), 1)
            row = result[0][0]
            self.assertEqual(row["person"].kind, "thing")
            self.assertIsNone(row["person"].family)
            self.assertEqual(row["name"].family, "string")
            self.assertEqual(row["name"].text, '"Ada"')
            self.assertEqual(row["score"].family, "decimal")
            self.assertEqual(row["score"].text, "+0010.00")
            self.assertEqual(result[0].to_dicts(text=True)[0]["score"], "+0010.00")

            database.execute(
                'add posit [{(+other, name)}, "Bob", \'2024-01-01\'], '
                "          [{(other, score)}, 20, '2024-01-01'];"
            )
            limited = database.execute_one(
                "search [{(?person, name)}, ?name, *] return ?person, ?name;",
                max_rows=1,
            )
            self.assertEqual(limited.row_count, 1)
            self.assertTrue(limited.limited)

        self.assertTrue(database.closed)
        with self.assertRaises(positorium.ClosedError):
            database.execute("add role never_added;")

    def test_constraint_revisions_across_scripts(self):
        with positorium.Database.memory() as database:
            body = "search ?p=[{(?o,quantity)},?n,*] where ?n < 0 return ?o,?p,?n;"
            database.execute("add role quantity; add posit [{(+o,quantity)},-5,@NOW];")
            revision = database.execute_one(
                'add constraint "Quantity" at @BOT {' + body + "};"
            )[0].reference("revision")
            database.execute('add constraint "Quantity" at @EOT {' + body + "};")
            checked = database.execute_one("check constraint $saved;", parameters={"saved": revision})
            self.assertEqual(checked[0]["report"].family, "json")
            report = json.loads(checked[0]["report"].text)
            self.assertEqual(report["verdict"], "violated")
            self.assertEqual(report["revision"], str(revision.identity))
            self.assertEqual(report["findings"][0]["observed"][2]["text"], "-5")
            self.assertEqual(report["findings"][0]["observed"][2]["family"], "integer")

    def test_typed_parameters_and_helpers(self):
        with positorium.Database.memory() as database:
            database.execute(
                "add role name, score; "
                "add posit [{(+person, name)}, \"Ada\", '2024-01-01'], "
                "          [{(person, score)}, +0010.00, '2024-01-01'];"
            )
            result = database.execute_one(
                "search [{(?person, name)}, $name, *], "
                "       [{(?person, score)}, ?score, *] as of $cutoff "
                "where ?score = $score return ?person, ?score;",
                parameters={
                    "name": positorium.literal("Ada"),
                    "score": positorium.raw_literal("10"),
                    "cutoff": positorium.time(date(2025, 1, 1)),
                },
            )
            self.assertEqual(result.row_count, 1)
            self.assertEqual(result[0]["score"].text, "+0010.00")

        self.assertEqual(positorium.literal(42).text, "42")
        self.assertEqual(positorium.literal(Decimal("10.00")).text, "10.00")
        self.assertEqual(positorium.Literal.certainty(-75).text, "-75%")
        self.assertEqual(positorium.literal({"name": "Ada"}).text, '{"name":"Ada"}')
        instant = datetime(2025, 1, 1, 2, 30, tzinfo=timezone.utc)
        self.assertEqual(positorium.time(instant).text, "'2025-01-01 02:30:00'")

    def test_multiple_results_and_execute_one_contract(self):
        with positorium.Database.memory() as database:
            result = database.execute(
                "add role name; "
                "add posit [{(+person, name)}, \"Ada\", @NOW]; "
                "search [{(?person, name)}, ?name, *] return ?name; "
                "search [{(?person, name)}, ?name, *] return ?person;"
            )
            self.assertEqual(len(result), 2)
            with self.assertRaisesRegex(ValueError, "exactly one"):
                database.execute_one(
                    "search [{(?person, name)}, ?name, *] return ?name; "
                    "search [{(?person, name)}, ?name, *] return ?person;"
                )

    def test_persistent_store_reopens_after_context_exit(self):
        with tempfile.TemporaryDirectory() as temporary:
            store = Path(temporary) / "python.store"
            with positorium.Database.open(store) as database:
                database.execute(
                    "add role name; add posit [{(+person, name)}, \"Ada\", '2024-01-01'];"
                )
                self.assertEqual(database.path, store)
                with self.assertRaises(positorium.PersistenceError):
                    positorium.Database.open(store)

            with positorium.Database.open(store) as reopened:
                result = reopened.execute_one(
                    "search [{(?person, name)}, ?name, *] return ?name;"
                )
                self.assertEqual(result[0]["name"].text, '"Ada"')

    def test_terrain_is_native_versioned_data(self):
        with positorium.Database.memory() as database:
            database.execute(
                "add role name; add posit [{(+person, name)}, \"Ada\", '2024-01-01'];"
            )
            report = database.terrain(as_of="2025-01-01")
            self.assertEqual(report["terrain_version"], positorium.TERRAIN_VERSION)
            self.assertEqual(report["resolved_as_of"], "'2025-01-01'")
            self.assertEqual(report["database"]["posits"], 1)

    def test_errors_are_specific_and_invalid_options_do_not_mutate(self):
        with positorium.Database.memory() as database:
            initial_roles = database.terrain()["database"]["roles"]
            with self.assertRaises(positorium.ParseError):
                database.execute("this is not Traqula;")
            with self.assertRaises(ValueError):
                database.execute("add role nope;", timeout=0)
            with self.assertRaises(TypeError):
                database.execute(
                    "add role nope;",
                    parameters={"value": "not a typed parameter"},
                )
            self.assertEqual(database.terrain()["database"]["roles"], initial_roles)


if __name__ == "__main__":
    unittest.main()
