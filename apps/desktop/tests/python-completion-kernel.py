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

        try:
            expect("ready", "ready", timeout=25)
            assert complete("columns", "unbound") == {}
            cold = execute("import sys; print(int('pandas' in sys.modules))")
            assert cold["count"] == 1 and cold["outputs"][0]["text"].strip() == "0", cold

            bindings = execute('''
import math
import pandas as pd
import types

calls = []
class ProbeMeta(type):
    def __getattribute__(self, name):
        if name in ("__dict__", "__mro__"):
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

            timings = []
            for _ in range(12):
                start = perf_counter()
                assert symbol("supported") == help_data
                timings.append((perf_counter() - start) * 1000)
            inspected = execute("del list, set, type, Exception; print(calls)")
            assert inspected["count"] == 3 and inspected["outputs"][0]["text"].strip() == "[]", inspected

            busy = send("execute", workdir=scratch, inputs=[], code="import time; time.sleep(0.5)")
            pending = send("complete_v1", mode="names", target=None, prefix="")
            expect(pending, "busy")
            assert symbol("supported", status="busy") is None
            expect(busy, "succeeded")

            execute("get_ipython().kernel.comm_manager.targets.pop('dataforge_completion_v1', None);")
            assert complete("names", status="unavailable") == {}
            expect(send("restart"), "restarted", timeout=25)
            assert complete("names", prefix="loaded") == {}
            assert symbol("supported") is None
            refreshed = execute("new_binding = True")
            assert refreshed["count"] == 1, refreshed
            assert complete("names", prefix="new_") == {"new_binding": "variable"}
            print("Python kernel completion and signature inspection passed accuracy, hook isolation, busy, unsupported, restart, and history checks")
            print(f"Warm signature inspection latency over {len(timings)} requests was {median(timings):.1f} ms median and {max(timings):.1f} ms maximum.")
        finally:
            send("shutdown")
            process.wait(timeout=10)


if __name__ == "__main__":
    run()
