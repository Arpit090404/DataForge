"""Exercise kernel autocomplete through the same JSONL protocol as the desktop."""
import json
from pathlib import Path
from queue import Queue
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
from time import perf_counter


def run():
    bridge = Path(__file__).resolve().parents[1] / "src-tauri" / "src" / "python_kernel.py"
    with TemporaryDirectory(prefix="dataforge-completion-") as scratch, subprocess.Popen(
        [sys.executable, str(bridge)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        text=True, encoding="utf-8",
    ) as process:
        replies = Queue()

        def collect():
            for line in process.stdout:
                replies.put(json.loads(line))

        Thread(target=collect, daemon=True).start()
        sequence = 0

        def send(action, **fields):
            nonlocal sequence
            sequence += 1
            request = {"version": 3, "id": str(sequence), "action": action, **fields}
            process.stdin.write(json.dumps(request) + "\n")
            process.stdin.flush()
            return request["id"]

        def expect(request_id, status, timeout=8):
            response = replies.get(timeout=timeout)
            assert response["id"] == request_id and response["status"] == status, response
            return response

        def execute(code, status="succeeded"):
            return expect(send("execute", workdir=scratch, code=code, inputs=[]), status)

        def complete(mode, target=None, prefix="", status="completed"):
            result = expect(send("complete_v1", mode=mode, target=target, prefix=prefix), status)
            return {item["name"]: item["kind"] for item in result["items"]}

        def symbol(name, target=None, status="completed"):
            result = expect(send("complete_v1", mode="symbol", target=target, name=name), status)
            return result.get("symbol")

        def summary(status="completed"):
            result = expect(send("complete_v1", mode="variables"), status)
            if status != "completed":
                assert "summary" not in result, result
                return {}, False
            data = result["summary"]
            return {row["name"]: row for row in data["variables"]}, data["truncated"]

        try:
            expect("ready", "ready", timeout=25)
            assert complete("columns", "unbound") == {}
            assert summary() == ({}, False)
            cold = execute("import sys; print(int('pandas' in sys.modules or 'numpy' in sys.modules))")
            assert cold["count"] == 1 and cold["outputs"][0]["text"].strip() == "0", cold

            bindings = execute('''
import math
import pandas as pd
import numpy as np
import types

calls = []
class ProbeMeta(type):
    def __getattribute__(self, name):
        if name in ("__dict__", "__mro__", "__name__"):
            calls.append("metaclass")
        return super().__getattribute__(name)

class Probe(metaclass=ProbeMeta):
    def __dir__(self):
        calls.append("dir")
        return []
    def __getattr__(self, name):
        calls.append("getattr")
        return None
    def __repr__(self):
        calls.append("repr")
        return "probe"
    @property
    def declared_property(self):
        calls.append("property")
        return 1
    def declared_method(self, count=1):
        """Count records in the probe."""
        calls.append("method")

    @classmethod
    def class_method(cls, batch):
        """Class-level operation."""
        calls.append("class method")

    @staticmethod
    def static_method(item):
        """Static operation."""
        calls.append("static method")

probe = Probe()
loaded_value = 42
round = loaded_value
trap_module = types.ModuleType("inert_fixture")
trap_module.visible = 1
def module_getattr(name):
    calls.append("module")
trap_module.__getattr__ = module_getattr

class Label:
    def __repr__(self):
        calls.append("label repr")
        return "label"
    def __str__(self):
        calls.append("label str")
        return "label"
def supported(positional, /, ordinary=Label(), *values, named=Label(), **flags):
    """Summarize the requested values.
    The returned text is local documentation."""
    calls.append("function")

bound = probe.declared_method
frame = pd.DataFrame([[17, 23, 91, 4]], columns=['amount', 'Gross total', 'Quarter "Q1"', Label()])
class FrameSubclass(pd.DataFrame):
    @property
    def columns(self):
        calls.append("subclass columns")
        return super().columns
subframe = FrameSubclass(frame)
string_frame = pd.DataFrame({"left": [1, 2], "right": [3, 4]}, index=["zone", "area"])
time_frame = pd.DataFrame({"left": [1, 2]}, index=pd.date_range("2026-01-01", periods=2))
poisoned_frame = pd.DataFrame({"left": [1, 2]})
object.__setattr__(poisoned_frame, "_mgr", probe)

class SneakyText(str):
    def __str__(self):
        calls.append("string subclass")
    def __len__(self):
        calls.append("string length")
    @property
    def __dict__(self):
        calls.append("string dictionary")

class SneakyList(list):
    def __len__(self):
        calls.append("list subclass")

class SneakyArray(np.ndarray):
    @property
    def shape(self):
        calls.append("array subclass")
        return ()

scalar_unicode = "🧪" * 150
scalar_escape = "row" + chr(10) + "value"
scalar_empty = ""
scalar_bool = True
scalar_float = 2.5
scalar_complex = 2 + 3j
scalar_none = None
scalar_huge = 10 ** 300
collection = [Label(), probe, "value"]
huge_range = range(10 ** 100)
sneaky_text = SneakyText("value")
sneaky_list = SneakyList(collection)
sneaky_array = np.zeros(1).view(SneakyArray)
array = np.zeros((2, 3, 4))
scalar_array = np.array(1)

class Key:
    def __hash__(self):
        return hash("missing_target")
    def __eq__(self, other):
        calls.append("key")
        return False
globals()[Key()] = 1

def injected(*args, **kwargs):
    calls.append("shadowed builtin")
    raise RuntimeError("completion ran a user binding")
list = set = type = Exception = injected
dataforge._export = lambda: "[]"
calls.clear()
''')
            assert bindings["count"] == 2, bindings
            assert complete("names", prefix="loaded") == {"loaded_value": "variable"}
            assert complete("names", prefix="math") == {"math": "module"}
            assert complete("members", "math", "sq") == {"sqrt": "method"}
            assert complete("members", "probe", "declared") == {
                "declared_property": "property", "declared_method": "method",
            }
            assert complete("members", "trap_module", "visible") == {"visible": "property"}
            assert complete("members", "trap_module", "not_exported") == {}
            assert complete("members", "missing_target") == {}
            assert complete("members", "frame", "am") == {"amount": "column"}
            assert complete("columns", "frame", "Gross") == {"Gross total": "column"}
            assert complete("columns", "frame", "Quarter") == {'Quarter "Q1"': "column"}
            assert complete("columns", "subframe") == {}
            assert complete("members", "probe.declared_property", status="unavailable") == {}
            help_data = symbol("supported")
            assert help_data == {
                "name": "supported",
                "parameters": [
                    {"name": "positional", "kind": "positional_only", "optional": False},
                    {"name": "ordinary", "kind": "positional_or_keyword", "optional": True},
                    {"name": "values", "kind": "var_positional", "optional": False},
                    {"name": "named", "kind": "keyword_only", "optional": True},
                    {"name": "flags", "kind": "var_keyword", "optional": False},
                ],
                "documentation": "Summarize the requested values. The returned text is local documentation.",
            }, help_data
            assert symbol("declared_method", "probe")["parameters"] == [
                {"name": "count", "kind": "positional_or_keyword", "optional": True},
            ]
            assert symbol("declared_method", "Probe")["parameters"][0]["name"] == "self"
            assert symbol("class_method", "Probe")["parameters"][0]["name"] == "batch"
            assert symbol("static_method", "probe")["parameters"][0]["name"] == "item"
            assert symbol("bound")["documentation"] == "Count records in the probe."
            assert "square root" in symbol("sqrt", "math")["documentation"]
            assert symbol("round") == {"name": "round", "parameters": None, "documentation": None}
            assert symbol("declared_property", "probe") is None
            assert symbol("not_exported", "trap_module") is None
            assert symbol("declared_method", "probe()", status="unavailable") is None

            entries, truncated = summary()
            assert not truncated, entries
            assert entries["loaded_value"]["scalar"] == "42", entries
            assert entries["scalar_bool"]["scalar"] == "True"
            assert entries["scalar_float"]["scalar"] == "2.5"
            assert entries["scalar_complex"]["scalar"] == "(2+3j)"
            assert entries["scalar_none"]["scalar"] == "None"
            assert entries["scalar_huge"]["scalar"] is None
            assert entries["scalar_empty"]["scalar"] == '""'
            assert entries["scalar_escape"]["scalar"] == '"row\\u000avalue"'
            assert entries["scalar_unicode"]["scalar"].endswith('…"')
            assert len(entries["scalar_unicode"]["scalar"].encode()) <= 384
            assert entries["collection"]["length"] == 3
            assert entries["huge_range"]["length"] is None
            assert entries["probe"] == {
                "name": "probe", "type_name": "Probe", "scalar": None, "length": None, "dimensions": None,
            }
            for name in ("subframe", "poisoned_frame", "sneaky_array", "sneaky_text", "sneaky_list"):
                assert all(entries[name][field] is None for field in ("scalar", "length", "dimensions")), entries[name]
            assert entries["frame"]["dimensions"] == [1, 4], entries["frame"]
            assert entries["string_frame"]["dimensions"] == [2, 2], entries["string_frame"]
            assert entries["time_frame"]["dimensions"] == [2, 1], entries["time_frame"]
            assert entries["array"]["dimensions"] == [2, 3, 4]
            assert entries["scalar_array"]["dimensions"] == []
            assert len(entries) <= 64 and not {"dataforge", "In", "Out"} & entries.keys()

            summary_timings = []
            timings = []
            for _ in range(12):
                start = perf_counter()
                assert symbol("supported") == help_data
                timings.append((perf_counter() - start) * 1000)
                start = perf_counter()
                assert summary() == (entries, False)
                summary_timings.append((perf_counter() - start) * 1000)
            inspected = execute("del list, set, type, Exception; print(calls)")
            assert inspected["count"] == 3 and inspected["outputs"][0]["text"].strip() == "[]", inspected

            execute("globals().update({'many_' + str(i): i for i in range(70)})")
            bounded, capped = summary()
            assert len(bounded) == 64 and capped, (len(bounded), capped)

            busy = send("execute", workdir=scratch, inputs=[], code="import time; time.sleep(0.5)")
            pending = send("complete_v1", mode="names", target=None, prefix="")
            expect(pending, "busy")
            assert symbol("supported", status="busy") is None
            assert summary(status="busy") == ({}, False)
            expect(busy, "succeeded")

            execute("get_ipython().kernel.comm_manager.targets.pop('dataforge_completion_v1', None);")
            assert complete("names", status="unavailable") == {}
            assert summary(status="unavailable") == ({}, False)
            expect(send("restart"), "restarted", timeout=25)
            assert complete("names", prefix="loaded") == {}
            assert summary() == ({}, False)
            assert symbol("supported") is None
            refreshed = execute("new_binding = True")
            assert refreshed["count"] == 1, refreshed
            assert complete("names", prefix="new_") == {"new_binding": "variable"}
            assert summary()[0]["new_binding"]["scalar"] == "True"
            print("Python kernel completion, signature inspection and variable summary passed accuracy, hook isolation, busy, unsupported, restart, and history checks")
            print(f"Warm variable summary latency over {len(summary_timings)} requests was {median(summary_timings):.1f} ms median and {max(summary_timings):.1f} ms maximum.")
            print(f"Warm signature inspection latency over {len(timings)} requests was {median(timings):.1f} ms median and {max(timings):.1f} ms maximum.")
        finally:
            send("shutdown")
            process.wait(timeout=10)


if __name__ == "__main__":
    run()
