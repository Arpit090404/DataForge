"""Trusted local Notebook bridge. Protocol: one JSON object per line, version 3."""
import ast
import base64
import binascii
import json
import re
import sys
import threading
import time
import uuid
from html.parser import HTMLParser

from jupyter_client import KernelManager

lock = threading.Lock()
manager = KernelManager()
manager.start_kernel()
client = manager.client()
client.start_channels()
client.wait_for_ready(timeout=15)
running = threading.Event()
input_ready = threading.Event()
input_response = {}
pending_input_id = None
MAX_OUTPUT_BYTES = 1024 * 1024
MAX_IMAGE_BYTES = 768 * 1024


# Installed once in the new kernel before the bridge becomes ready. Typing sends
# only a Jupyter comm message containing literal names and a prefix.
COMPLETION_TARGET = "dataforge_completion_v1"
COMPLETION_TIMEOUT = 0.22
COMPLETION_LIMIT = 64
COMPLETION_NAME_BYTES = 255
SUMMARY_LIMIT = 64
SUMMARY_MAX_DIMENSIONS = 16
SUMMARY_MAX_SAFE_INTEGER = 9_007_199_254_740_991
COMPLETION_SETUP = r'''
def _dataforge_register_completion(shell):
    import itertools
    import keyword
    import sys
    import types

    # Bind these before user cells can shadow names. Only raw dictionaries and
    # exact native descriptors are used during lookup.
    object_type, string_type, dictionary_type, list_type = type, str, dict, list
    tuple_type, make_set, failure_type = tuple, set, Exception
    integer_type, none_type, range_type, overflow_type = int, type(None), range, OverflowError
    simple_numbers = (bool, float, complex)
    collection_types = (list, tuple, dict, set, frozenset, bytes, bytearray, range)
    character_code, all_items = ord, all
    type_name = type.__dict__["__name__"].__get__
    hidden_summary_names = ("In", "Out", "get_ipython", "exit", "quit", "open", "dataforge")
    function_type, bound_method_type = types.FunctionType, types.MethodType
    static_method_type, class_method_type = staticmethod, classmethod
    native_docs_types = (types.BuiltinFunctionType, types.MethodDescriptorType,
                         types.ClassMethodDescriptorType, types.WrapperDescriptorType)
    type_fields = type.__dict__["__dict__"].__get__
    class_mro = type.__dict__["__mro__"].__get__
    module_type = types.ModuleType
    module_fields = module_type.__dict__["__dict__"].__get__
    getset_type = types.GetSetDescriptorType
    member_type = types.MemberDescriptorType
    wrapper_type = types.WrapperDescriptorType
    method_types = (
        types.FunctionType, types.BuiltinFunctionType, types.MethodType,
        types.MethodDescriptorType, types.ClassMethodDescriptorType,
        wrapper_type, staticmethod, classmethod,
    )
    take, iterate_range, minimum, size, any_items = itertools.islice, range, min, len, any
    is_keyword = keyword.iskeyword
    loaded_modules = sys.modules
    user_names = shell.user_ns
    missing = object()

    def name_ok(name, field):
        return (object_type(name) is string_type and 0 < size(name) <= 255 and
                name.isprintable() and size(name.encode("utf-8")) <= 255 and
                (field or name.isidentifier() and not is_keyword(name)))

    def field_of(fields, name):
        # String lookup in an arbitrary user dictionary can call a colliding key's __eq__.
        for key, value in take(fields.items(), 4096):
            if object_type(key) is string_type and key == name:
                return value
        return missing

    def loaded_type(module_name, name):
        module = field_of(loaded_modules, module_name)
        if object_type(module) is module_type:
            return field_of(module_fields(module), name)
        return missing

    def raw_member(owner_type, name):
        for owner in class_mro(owner_type)[:32]:
            descriptor = field_of(type_fields(owner), name)
            if descriptor is not missing:
                return descriptor
        return missing

    def native_storage(value, name):
        descriptor = raw_member(object_type(value), name)
        descriptor_type = object_type(descriptor)
        if descriptor_type is getset_type or descriptor_type is member_type:
            return descriptor_type.__get__(descriptor, value, object_type(value))
        return missing

    def stored_field(value, name):
        fields = native_storage(value, "__dict__")
        if object_type(fields) is dictionary_type:
            member = field_of(fields, name)
            if member is not missing:
                return member
        return native_storage(value, name)

    def frame_columns(value):
        frame_type = loaded_type("pandas.core.frame", "DataFrame")
        if object_type(value) is not frame_type:
            return
        manager = stored_field(value, "_mgr")
        manager_type = object_type(manager)
        if (manager_type is not loaded_type("pandas.core.internals.managers", "BlockManager") and
                manager_type is not loaded_type("pandas.core.internals.array_manager", "ArrayManager")):
            return
        axes = stored_field(manager, "axes")
        if object_type(axes) is not list_type or not axes:
            return
        columns = axes[0]
        if object_type(columns) is not loaded_type("pandas.core.indexes.base", "Index"):
            return
        values = stored_field(columns, "_data")
        if object_type(values) is loaded_type("pandas.core.arrays.string_", "StringArray"):
            values = stored_field(values, "_ndarray")
        array_type = loaded_type("numpy", "ndarray")
        if object_type(values) is not array_type:
            return
        item = raw_member(array_type, "__getitem__")
        length = raw_member(array_type, "__len__")
        if object_type(item) is not wrapper_type or object_type(length) is not wrapper_type:
            return
        numpy_string = loaded_type("numpy", "str_")
        for position in iterate_range(minimum(length(values), 4096)):
            name = item(values, position)
            if object_type(name) is numpy_string:
                name = string_type.__str__(name)
            if name_ok(name, True):
                yield name

    def kind_of(value, default):
        value_type = object_type(value)
        if value_type is module_type:
            return "module"
        if any_items(value_type is method_type for method_type in method_types):
            return "method"
        return default

    def choices(mode, target, prefix):
        items = {}
        seen = make_set()

        def add(name, kind):
            if name_ok(name, kind == "column" and mode == "columns") and name.startswith(prefix) and name not in items:
                items[name] = kind

        if object_type(user_names) is not dictionary_type:
            return items
        if mode == "names":
            for name, value in take(user_names.items(), 4096):
                if name_ok(name, False) and not name.startswith("_") and name not in ("In", "Out"):
                    add(name, kind_of(value, "variable"))
                    if size(items) == 64:
                        break
            return items

        value = field_of(user_names, target)
        if value is missing:
            return items
        if mode == "members":
            if object_type(value) is module_type:
                namespaces = (module_fields(value),)
            else:
                # The built-in type descriptors bypass custom metaclasses.
                value_type = object_type(value)
                owner_type = value if any_items(base is object_type for base in class_mro(value_type)) else value_type
                namespaces = (type_fields(owner) for owner in class_mro(owner_type)[:32])
            for namespace in namespaces:
                for name, member in take(namespace.items(), 4096):
                    if name_ok(name, False) and not name.startswith("_") and name not in seen:
                        seen.add(name)
                        add(name, kind_of(member, "property"))
                        if size(items) == 64:
                            return items
        for name in frame_columns(value):
            if mode == "columns" or name not in seen:
                add(name, "column")
                if size(items) == 64:
                    break
        return items

    def function_parameters(function, bound):
        code = function.__code__
        positional = code.co_argcount
        positional_only = code.co_posonlyargcount
        keywords_only = code.co_kwonlyargcount
        variadic = positional + keywords_only
        parameter_count = variadic + (1 if code.co_flags & 4 else 0) + (1 if code.co_flags & 8 else 0)
        if parameter_count > 32 or code.co_nlocals > 4096:
            return None
        names = code.co_varnames
        defaults = function.__defaults__
        optional_positional = size(defaults) if object_type(defaults) is tuple_type else 0
        keyword_defaults = function.__kwdefaults__

        def parameter(index, kind, optional=False):
            return {"name": names[index], "kind": kind, "optional": optional}

        args = [
            parameter(index, "positional_only" if index < positional_only else "positional_or_keyword",
                      index >= positional - optional_positional)
            for index in iterate_range(1 if bound else 0, positional)
        ]
        if code.co_flags & 4:
            args.append(parameter(variadic, "var_positional"))
            variadic += 1
        for index in iterate_range(positional, positional + keywords_only):
            has_default = object_type(keyword_defaults) is dictionary_type and field_of(keyword_defaults, names[index]) is not missing
            args.append(parameter(index, "keyword_only", has_default))
        if code.co_flags & 8:
            args.append(parameter(variadic, "var_keyword"))
        return None if any_items(not name_ok(arg["name"], False) for arg in args) else args

    def symbol_info(target, name):
        if object_type(user_names) is not dictionary_type:
            return None
        value = field_of(user_names, name if target is None else target)
        if value is missing:
            return None
        bound = False
        if target is not None:
            value_type = object_type(value)
            if value_type is module_type:
                value = field_of(module_fields(value), name)
            else:
                is_class = any_items(base is object_type for base in class_mro(value_type))
                value = raw_member(value if is_class else value_type, name)
                descriptor_type = object_type(value)
                if descriptor_type is static_method_type or descriptor_type is class_method_type:
                    bound = descriptor_type is class_method_type
                    value = value.__func__
                elif descriptor_type is function_type:
                    bound = not is_class

        value_type = object_type(value)
        parameters = None
        if value_type is bound_method_type:
            value = value.__func__
            value_type = object_type(value)
            bound = True
        if value_type is function_type:
            parameters = function_parameters(value, bound)
            doc = value.__doc__
        elif any_items(value_type is kind for kind in native_docs_types):
            doc = value.__doc__
        elif value_type is module_type:
            doc = field_of(module_fields(value), "__doc__")
        elif any_items(base is object_type for base in class_mro(value_type)):
            doc = field_of(type_fields(value), "__doc__")
        else:
            # A present top-level binding can shadow a curated built-in.
            return {"name": name, "parameters": None, "documentation": None} if target is None else None

        documentation = None
        if object_type(doc) is string_type:
            # Normalize only exact strings and keep a printable wire excerpt.
            excerpt = " ".join(doc[:512].split())
            if excerpt and excerpt.isprintable():
                documentation = excerpt
        if parameters is None and documentation is None:
            return None
        return {"name": name, "parameters": parameters, "documentation": documentation}

    def variable_summary():
        limit, scan_limit = 64, 4096
        rows = []
        if object_type(user_names) is not dictionary_type:
            return None
        array_type = loaded_type("numpy", "ndarray")
        frame_type = loaded_type("pandas.core.frame", "DataFrame")
        manager_type = loaded_type("pandas.core.internals.managers", "BlockManager")
        native_manager = loaded_type("pandas._libs.internals", "BlockManager")
        range_index = loaded_type("pandas.core.indexes.range", "RangeIndex")
        regular_index = loaded_type("pandas.core.indexes.base", "Index")
        backed_indexes = (
            regular_index,
            loaded_type("pandas.core.indexes.datetimes", "DatetimeIndex"),
            loaded_type("pandas.core.indexes.timedeltas", "TimedeltaIndex"),
            loaded_type("pandas.core.indexes.period", "PeriodIndex"),
        )
        backed_arrays = (
            loaded_type("pandas.core.arrays.string_", "StringArray"),
            loaded_type("pandas.core.arrays.datetimes", "DatetimeArray"),
            loaded_type("pandas.core.arrays.timedeltas", "TimedeltaArray"),
            loaded_type("pandas.core.arrays.period", "PeriodArray"),
        )
        backed_owner = loaded_type("pandas._libs.arrays", "NDArrayBacked")

        def native_field(value, owner, name):
            # Accept only the designated native descriptor, never an instance lookup,
            # an arbitrary property, or an alias to another descriptor.
            if not any_items(base is owner for base in class_mro(object_type(value))[:32]):
                return missing
            descriptor = field_of(type_fields(owner), name)
            descriptor_type = object_type(descriptor)
            if ((descriptor_type is getset_type or descriptor_type is member_type) and
                    descriptor.__name__ == name and descriptor.__objclass__ is owner):
                return descriptor_type.__get__(descriptor, value, object_type(value))
            return missing

        def stored_item(value, name):
            descriptor = raw_member(object_type(value), "__dict__")
            if object_type(descriptor) is not getset_type or descriptor.__name__ != "__dict__":
                return missing
            fields = getset_type.__get__(descriptor, value, object_type(value))
            return field_of(fields, name) if object_type(fields) is dictionary_type else missing

        def bounded_size(value):
            try:
                count = size(value)
                return count if count <= 9_007_199_254_740_991 else None
            except overflow_type:
                return None

        def array_dimensions(value):
            if object_type(value) is not array_type:
                return None
            shape = native_field(value, array_type, "shape")
            if (object_type(shape) is tuple_type and size(shape) <= 16 and
                    all_items(object_type(axis) is integer_type and 0 <= axis <= 9_007_199_254_740_991 for axis in shape)):
                return list_type(shape)
            return None

        def index_length(axis):
            kind = object_type(axis)
            if kind is range_index:
                values = stored_item(axis, "_range")
                return bounded_size(values) if object_type(values) is range_type else None
            if not any_items(kind is index_type for index_type in backed_indexes):
                return None
            values = stored_item(axis, "_data")
            if any_items(object_type(values) is storage_type for storage_type in backed_arrays):
                values = native_field(values, backed_owner, "_ndarray")
            shape = array_dimensions(values)
            return shape[0] if shape and size(shape) == 1 else None

        def frame_dimensions(value):
            manager = stored_item(value, "_mgr")
            if object_type(manager) is not manager_type:
                return None
            axes = native_field(manager, native_manager, "axes")
            if object_type(axes) is not list_type or size(axes) != 2:
                return None
            columns, index = index_length(axes[0]), index_length(axes[1])
            return [index, columns] if index is not None and columns is not None else None

        def scalar_value(value, value_type):
            if value_type is none_type:
                return "None"
            if value_type is integer_type:
                return string_type(value) if integer_type.bit_length(value) <= 256 else None
            if any_items(value_type is kind for kind in simple_numbers):
                return string_type(value)
            if value_type is string_type:
                preview = "".join(
                    "\\" + char if char in ('"', "\\") else char if char.isprintable()
                    else "\\u%04x" % character_code(char)
                    for char in value[:96]
                )
                if size(value) > 96 or size(preview) > 94:
                    preview = preview[:93] + "…"
                return '"' + preview + '"'
            return None

        for name, value in take(user_names.items(), scan_limit):
            if not name_ok(name, False) or name.startswith("_") or name in hidden_summary_names:
                continue
            if size(rows) == limit:
                return {"variables": rows, "truncated": True}
            value_type = object_type(value)
            name_of_type = type_name(value_type)
            if not name_ok(name_of_type, True):
                name_of_type = "object"
            item = {"name": name, "type_name": name_of_type, "scalar": scalar_value(value, value_type),
                    "length": None, "dimensions": None}
            if any_items(value_type is kind for kind in collection_types):
                item["length"] = bounded_size(value)
            elif value_type is array_type or value_type is frame_type:
                try:
                    item["dimensions"] = array_dimensions(value) if value_type is array_type else frame_dimensions(value)
                except failure_type:
                    pass
            rows.append(item)
        return {"variables": rows, "truncated": size(user_names) > scan_limit}

    def complete(comm, message):
        try:
            data = message["content"]["data"]
            mode = data["mode"]
            if mode == "variables":
                summary = variable_summary()
                comm.send({"status": "completed" if summary is not None else "unavailable", "summary": summary})
                return
            target = data["target"]
            if mode == "symbol":
                name = data["name"]
                if not name_ok(name, False) or (target is not None and not name_ok(target, False)):
                    comm.send({"status": "unavailable", "symbol": None})
                    return
                comm.send({"status": "completed", "symbol": symbol_info(target, name)})
                return
            prefix = data["prefix"]
            if (mode not in ("names", "members", "columns") or
                    not (target is None if mode == "names" else name_ok(target, False)) or
                    object_type(prefix) is not string_type or size(prefix) > 255 or
                    size(prefix.encode("utf-8")) > 255):
                comm.send({"status": "unavailable", "items": []})
                return
            items = choices(mode, target, prefix)
            comm.send({"status": "completed", "items": [
                {"name": name, "kind": kind} for name, kind in items.items()
            ]})
        except failure_type:
            comm.send({"status": "unavailable", "items": []})
        finally:
            comm.close()

    shell.kernel.comm_manager.register_target("dataforge_completion_v1", complete)

_dataforge_register_completion(get_ipython())
del _dataforge_register_completion
'''


class DataFrameTable(HTMLParser):
    """Extract text cells from Pandas' table representation; never pass HTML onward."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.in_table = False
        self.section = None
        self.row = None
        self.cell = None
        self.headers = []
        self.rows = []
        self.truncated = False
        self.ignore = 0

    def handle_starttag(self, tag, attrs):
        if tag == "table" and not self.in_table and "dataframe" in dict(attrs).get("class", "").split():
            self.in_table = True
        elif self.in_table:
            if tag in ("script", "style"):
                self.ignore += 1
            elif tag in ("thead", "tbody"):
                self.section = tag
            elif tag == "tr":
                self.row = []
            elif tag in ("td", "th") and self.row is not None:
                self.cell = []

    def handle_data(self, data):
        if self.cell is not None and not self.ignore:
            self.cell.append(data)

    def handle_endtag(self, tag):
        if not self.in_table:
            return
        if tag in ("script", "style") and self.ignore:
            self.ignore -= 1
        elif tag in ("td", "th") and self.cell is not None:
            if len(self.row) < 64:
                self.row.append("".join(self.cell).strip()[:4096])
            else:
                self.truncated = True
            self.cell = None
        elif tag == "tr" and self.row is not None:
            if self.section == "thead":
                self.headers = self.row
            elif len(self.rows) < 200:
                self.rows.append(self.row)
            else:
                self.truncated = True
            self.row = None
        elif tag in ("thead", "tbody"):
            self.section = None
        elif tag == "table":
            self.in_table = False


def rich_output(content):
    bundle = content.get("data", {})
    plain = str(bundle.get("text/plain", ""))
    html = bundle.get("text/html")
    if isinstance(html, str) and len(html.encode("utf-8")) <= MAX_OUTPUT_BYTES:
        table = DataFrameTable()
        table.feed(html)
        if table.headers:
            columns = table.headers[:64]
            rows = [row[:64] for row in table.rows]
            return {"kind": "table", "text": plain[:8192], "columns": columns, "rows": rows, "truncated": table.truncated}
    for mime, signature in (("image/png", b"\x89PNG\r\n\x1a\n"), ("image/jpeg", b"\xff\xd8\xff")):
        encoded = bundle.get(mime)
        if not isinstance(encoded, str) or len(encoded) > MAX_IMAGE_BYTES * 4 // 3 + 16:
            continue
        try:
            raw = base64.b64decode(encoded, validate=True)
        except (ValueError, binascii.Error):
            continue
        if raw.startswith(signature) and len(raw) <= MAX_IMAGE_BYTES:
            return {"kind": "image", "text": plain[:8192], "mime": mime, "data": encoded}
    return {"kind": "result", "text": plain or "[Unsupported rich output]"}


def output_size(item):
    if item["kind"] == "image":
        return len(item["data"]) * 3 // 4 + len(item["text"].encode("utf-8"))
    if item["kind"] == "table":
        return sum(len(cell.encode("utf-8")) for row in [item["columns"], *item["rows"]] for cell in row) + len(item["text"].encode("utf-8"))
    return len(item["text"].encode("utf-8"))


def send(value):
    with lock:
        sys.stdout.write(json.dumps({"version": 3, **value}, ensure_ascii=True) + "\n")
        sys.stdout.flush()


def install_inputs(inputs, workdir):
    # Silent setup does not consume a user execution count or echo transferred values.
    payload = json.dumps(inputs, ensure_ascii=False)
    setup = '''import os as _df_os
if "_df_host_workdir" not in globals() or _df_os.path.normcase(_df_os.getcwd()) == _df_os.path.normcase(_df_host_workdir):
    _df_os.chdir(''' + repr(workdir) + ''')
    _df_host_workdir = _df_os.getcwd()
import json as _df_json
from decimal import Decimal as _df_Decimal
class _DataForgeInputs:
    def __init__(self, payload):
        self._inputs = _df_json.loads(payload)
        self._publications = {}
    def _frame(self, kind, selected_id=None):
        import pandas as _df_pd
        if selected_id is not None and not isinstance(selected_id, str):
            raise ValueError("Use a registered dataset or result name")
        matches = [item for item in self._inputs if item["kind"] == kind and
                   (selected_id is None or selected_id in (item["id"], item.get("name")))]
        if not matches and selected_id is not None:
            response = _df_json.loads(input("DATAFORGE_INPUT:" + kind + ":" + selected_id))
            if response.get("error"):
                raise ValueError(response["error"])
            item = response["input"]
            self._inputs.append(item)
            matches = [item]
        if len(matches) != 1:
            raise ValueError("Dataset unavailable or ambiguous. Use a registered name or stable dataset_<id> handle")
        item = matches[0]
        columns = {}
        for index, column in enumerate(item["columns"]):
            values = [row[index] for row in item["rows"]]
            data_type = column["data_type"]
            if data_type == "integer":
                converted = [int(value) if value is not None else None for value in values]
                try:
                    series = _df_pd.Series(_df_pd.array(converted, dtype="Int64"))
                except (OverflowError, TypeError, ValueError):
                    series = _df_pd.Series(converted, dtype=object)
            elif data_type == "decimal":
                series = _df_pd.Series([_df_Decimal(value) if value is not None else None for value in values], dtype=object)
            elif data_type == "boolean":
                series = _df_pd.Series(_df_pd.array([None if value is None else value.lower() == "true" for value in values], dtype="boolean"))
            else:
                series = _df_pd.Series(values, dtype="string")
            columns[column["name"]] = series
        frame = _df_pd.DataFrame(columns)
        frame.attrs["dataforge"] = {key: item[key] for key in ("kind", "id", "source_fingerprint", "representation_id", "duckdb_version", "has_more")}
        frame.attrs["dataforge"]["extent"] = "complete" if not item["has_more"] else "truncated"
        return frame
    def dataset(self, dataset_id=None):
        return self._frame("dataset", dataset_id)
    def sql_result(self, execution_id=None):
        return self._frame("sql_result", execution_id)
    def result(self, name):
        return self._frame("named_result", name)
    def file(self, name):
        if not isinstance(name, str) or not name:
            raise ValueError("Use a registered dataset name or stable dataset_<id> handle")
        response = _df_json.loads(input("DATAFORGE_INPUT:file:" + name))
        if response.get("error"):
            raise ValueError(response["error"])
        return response["file"]["path"]
    def publish(self, name, frame):
        import pandas as _df_pd
        if not isinstance(name, str) or not isinstance(frame, _df_pd.DataFrame):
            raise ValueError("Publish requires a result name and Pandas DataFrame")
        if name in self._publications:
            raise ValueError("Publish each result name once per cell")
        if len(frame) > 100000 or len(frame.columns) == 0 or len(frame.columns) > 128 or len(frame) * len(frame.columns) > 1000000:
            raise ValueError("Published results require 1-128 columns, at most 100,000 complete rows, and at most 1,000,000 cells")
        names = list(frame.columns)
        if any(not isinstance(n, str) or not n or len(n) > 255 for n in names) or len({n.lower() for n in names}) != len(names):
            raise ValueError("Published results require unique nonempty text column names")
        columns = []
        for name_column in names:
            series = frame[name_column]
            dtype = series.dtype
            if _df_pd.api.types.is_bool_dtype(dtype):
                kind = "boolean"
            elif _df_pd.api.types.is_integer_dtype(dtype):
                kind = "integer"
            elif _df_pd.api.types.is_float_dtype(dtype) or series.dropna().map(lambda v: isinstance(v, _df_Decimal)).all() and len(series.dropna()):
                kind = "decimal"
            else:
                kind = "text"
            columns.append({"name": name_column, "data_type": kind})
        rows = []
        for row in frame.itertuples(index=False, name=None):
            values = []
            for value in row:
                if hasattr(value, "item") and not isinstance(value, (str, int, float, bool, _df_Decimal)):
                    value = value.item()
                if value is None or value is _df_pd.NA or isinstance(value, float) and _df_pd.isna(value):
                    values.append(None)
                elif isinstance(value, (str, int, float, bool, _df_Decimal)):
                    values.append(str(value).lower() if isinstance(value, bool) else str(value))
                else:
                    raise ValueError("Published DataFrames must contain scalar values")
            rows.append(values)
        item = {"name": name, "columns": columns, "rows": rows}
        if len(_df_json.dumps(item).encode("utf-8")) > 8 * 1024 * 1024:
            raise ValueError("Published result exceeds the 8 MiB analytical limit")
        self._publications[name] = item
        return frame
    def _export(self):
        payload = _df_json.dumps(list(self._publications.values()), ensure_ascii=True)
        if len(payload.encode("utf-8")) > 16 * 1024 * 1024:
            raise ValueError("Published results exceed the 16 MiB combined budget")
        return payload
dataforge = _DataForgeInputs(''' + repr(payload) + ''')'''
    message_id = client.execute(setup, silent=True, store_history=False, allow_stdin=False)
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        try:
            reply = client.get_shell_msg(timeout=1)
        except Exception:
            continue
        if reply.get("parent_header", {}).get("msg_id") != message_id:
            continue
        if reply["content"].get("status") != "ok":
            raise RuntimeError("DataForge input setup failed: " + str(reply["content"].get("evalue", "unknown error"))[:300])
        return
    raise TimeoutError("DataForge input setup timed out")


def execute(command):
    global pending_input_id
    outputs = []
    size = 0
    count = None
    status = "succeeded"
    publications = []
    try:
        inputs = list(command.get("inputs", []))
        install_inputs(inputs, command["workdir"])
        message_id = client.execute(command["code"], store_history=True, allow_stdin=True, stop_on_error=True)
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            try:
                request = client.get_stdin_msg(timeout=0.01)
            except Exception:
                request = None
            if request and request.get("parent_header", {}).get("msg_id") == message_id:
                prompt = request.get("content", {}).get("prompt", "")
                parts = prompt.split(":", 2)
                if len(parts) != 3 or parts[0] != "DATAFORGE_INPUT" or parts[1] not in ("dataset", "named_result", "file") or not parts[2]:
                    client.input(json.dumps({"error": "Interactive input is unavailable in Notebook cells"}))
                    continue
                input_ready.clear()
                input_response.clear()
                pending_input_id = command["id"]
                send({"id": command["id"], "status": "input_request", "kind": parts[1], "name": parts[2]})
                if not input_ready.wait(30):
                    client.input(json.dumps({"error": "Analytical input request timed out"}))
                elif input_response.get("error"):
                    client.input(json.dumps({"error": input_response["error"]}))
                elif parts[1] == "file":
                    client.input(json.dumps({"file": input_response["file"]}, ensure_ascii=False))
                else:
                    item = input_response["input"]
                    inputs.append(item)
                    client.input(json.dumps({"input": item}, ensure_ascii=False))
                pending_input_id = None
            try:
                event = client.get_iopub_msg(timeout=0.2)
            except Exception:
                continue
            if event.get("parent_header", {}).get("msg_id") != message_id:
                continue
            kind = event["header"]["msg_type"]
            content = event["content"]
            if kind == "execute_input":
                count = content.get("execution_count")
            elif kind in ("stream", "execute_result", "display_data", "error"):
                if kind == "stream":
                    item = {"kind": content.get("name", "stdout"), "text": content.get("text", "")}
                elif kind in ("execute_result", "display_data"):
                    count = content.get("execution_count", count)
                    item = rich_output(content)
                else:
                    status = "failed"
                    item = {"kind": "error", "text": "\n".join(content.get("traceback", []))}
                item["text"] = re.sub(r"\x1b\[[0-9;]*m", "", str(item["text"]))
                size += output_size(item)
                if size > MAX_OUTPUT_BYTES:
                    outputs.append({"kind": "error", "text": "Output exceeded 1 MB and was truncated."})
                    status = "failed"
                    manager.interrupt_kernel()
                    break
                outputs.append(item)
            elif kind == "status" and content.get("execution_state") == "idle":
                break
        else:
            status = "interrupted"
            manager.interrupt_kernel()
            outputs.append({"kind": "error", "text": "Execution exceeded 60 seconds."})
        if status == "succeeded":
            export_id = client.execute("", silent=True, store_history=False, allow_stdin=False,
                                       user_expressions={"published": "dataforge._export()"})
            export_reply = None
            export_deadline = time.monotonic() + 15
            while time.monotonic() < export_deadline:
                candidate = client.get_shell_msg(timeout=max(0.1, export_deadline - time.monotonic()))
                if candidate.get("parent_header", {}).get("msg_id") == export_id:
                    export_reply = candidate
                    break
            if export_reply is None or export_reply["content"].get("status") != "ok":
                raise RuntimeError("Published results could not be read from the kernel")
            expression = export_reply["content"]["user_expressions"]["published"]
            if expression.get("status") != "ok":
                raise RuntimeError("Published results could not be serialized")
            publications = json.loads(ast.literal_eval(expression["data"]["text/plain"]))
    except Exception as exc:
        status = "failed"
        outputs.append({"kind": "error", "text": str(exc)[:500]})
    finally:
        pending_input_id = None
        running.clear()
        send({"id": command["id"], "status": status, "count": count, "outputs": outputs, "publications": publications})



def install_completion():
    """Install the fixed comm target. Unsupported kernels still execute cells."""
    try:
        message_id = client.execute(COMPLETION_SETUP, silent=True, store_history=False, allow_stdin=False)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            reply = client.get_shell_msg(timeout=max(0.01, deadline - time.monotonic()))
            if reply.get("parent_header", {}).get("msg_id") == message_id:
                return reply["content"].get("status") == "ok"
    except Exception:
        pass
    return False


def completion_identifier(name):
    return (type(name) is str and len(name) <= COMPLETION_NAME_BYTES and name.isidentifier()
            and len(name.encode("utf-8")) <= COMPLETION_NAME_BYTES)


def valid_symbol(symbol, name):
    if type(symbol) is not dict or symbol.keys() != {"name", "parameters", "documentation"} or symbol["name"] != name:
        return False
    parameters, doc = symbol["parameters"], symbol["documentation"]
    if doc is not None and (type(doc) is not str or len(doc) > 512 or not doc.isprintable()):
        return False
    return parameters is None or (type(parameters) is list and len(parameters) <= 32 and all(
        type(parameter) is dict and parameter.keys() == {"name", "kind", "optional"}
        and completion_identifier(parameter["name"]) and type(parameter["optional"]) is bool
        and parameter["kind"] in ("positional_only", "positional_or_keyword", "var_positional", "keyword_only", "var_keyword")
        for parameter in parameters
    ))


def valid_summary(summary):
    if (type(summary) is not dict or summary.keys() != {"variables", "truncated"} or
            type(summary["truncated"]) is not bool or type(summary["variables"]) is not list or
            len(summary["variables"]) > SUMMARY_LIMIT):
        return False

    def text(value, limit):
        return (type(value) is str and 0 < len(value) <= limit and value.isprintable() and
                len(value.encode("utf-8")) <= limit)

    def count(value):
        return type(value) is int and 0 <= value <= SUMMARY_MAX_SAFE_INTEGER

    return all(
        type(row) is dict and row.keys() == {"name", "type_name", "scalar", "length", "dimensions"}
        and completion_identifier(row["name"]) and text(row["type_name"], COMPLETION_NAME_BYTES)
        and (row["scalar"] is None or text(row["scalar"], 384))
        and (row["length"] is None or count(row["length"]))
        and (row["dimensions"] is None or (type(row["dimensions"]) is list
             and len(row["dimensions"]) <= SUMMARY_MAX_DIMENSIONS and all(map(count, row["dimensions"]))))
        and sum(row[field] is not None for field in ("scalar", "length", "dimensions")) <= 1
        for row in summary["variables"]
    )


def complete_kernel(command):
    response = {"id": command["id"], "status": "unavailable", "items": []}
    if running.is_set():
        response["status"] = "busy"
        return response
    if not completion_ready:
        return response

    target = command.get("target")
    mode = command.get("mode")
    if mode == "variables":
        request = {"mode": mode}
    elif mode == "symbol":
        name = command.get("name")
        if not completion_identifier(name) or (target is not None and not completion_identifier(target)):
            return response
        request = {"target": target, "mode": mode, "name": name}
    else:
        prefix = command.get("prefix")
        if (mode not in ("names", "members", "columns") or
                not (target is None if mode == "names" else completion_identifier(target)) or
                type(prefix) is not str or len(prefix) > COMPLETION_NAME_BYTES or
                len(prefix.encode("utf-8")) > COMPLETION_NAME_BYTES):
            return response
        request = {"target": target, "mode": mode, "prefix": prefix}

    # Each comm is single-use. A late event from a timed out request is ignored.
    comm_id = uuid.uuid4().hex
    try:
        message = client.session.msg("comm_open", content={
            "comm_id": comm_id,
            "target_name": COMPLETION_TARGET,
            "data": request,
        })
        message_id = message["header"]["msg_id"]
        client.shell_channel.send(message)
        deadline = time.monotonic() + COMPLETION_TIMEOUT
        while time.monotonic() < deadline:
            event = client.get_iopub_msg(timeout=max(0.001, deadline - time.monotonic()))
            content = event.get("content", {})
            if (event.get("parent_header", {}).get("msg_id") != message_id or
                    content.get("comm_id") != comm_id):
                continue
            event_type = event.get("msg_type")
            if event_type == "comm_close":
                break
            if event_type == "comm_msg":
                data = content.get("data", {})
                if mode == "variables":
                    summary = data.get("summary")
                    if data.get("status") == "completed" and valid_summary(summary):
                        response.update(status="completed", summary=summary)
                    break
                if mode == "symbol" and data.get("status") == "completed":
                    symbol = data.get("symbol")
                    if symbol is None or valid_symbol(symbol, name):
                        response.update(status="completed", symbol=symbol)
                    break
                items = data.get("items")
                if data.get("status") == "completed" and type(items) is list and len(items) <= COMPLETION_LIMIT:
                    response["status"] = "completed"
                    response["items"] = [
                        {"name": item["name"], "kind": item["kind"]}
                        for item in items
                        if type(item) is dict and type(item.get("name")) is str and
                        0 < len(item["name"]) <= COMPLETION_NAME_BYTES and
                        item["name"].isprintable() and len(item["name"].encode("utf-8")) <= COMPLETION_NAME_BYTES and
                        item.get("kind") in ("variable", "module", "method", "property", "column")
                    ]
                break
    except Exception:
        pass
    return response


try:
    completion_ready = install_completion()
    send({"id": "ready", "status": "ready", "python": sys.version.split()[0]})
    for line in sys.stdin:
        command = {}
        try:
            command = json.loads(line)
            if command.get("version") != 3:
                raise ValueError("Unsupported bridge version")
            action = command.get("action")
            if action == "execute":
                if running.is_set():
                    send({"id": command["id"], "status": "busy", "outputs": []})
                else:
                    running.set()
                    threading.Thread(target=execute, args=(command,), daemon=True).start()
            elif action == "complete_v1":
                send(complete_kernel(command))
            elif action == "interrupt":
                manager.interrupt_kernel()
            elif action == "inputs" and running.is_set() and command.get("id") == pending_input_id:
                input_response.clear()
                input_response.update(command)
                input_ready.set()
            elif action == "restart" and not running.is_set():
                client.stop_channels()
                manager.restart_kernel(now=True)
                client = manager.client()
                client.start_channels()
                client.wait_for_ready(timeout=15)
                completion_ready = install_completion()
                send({"id": command["id"], "status": "restarted"})
            elif action == "shutdown":
                break
        except Exception as exc:
            send({"id": command.get("id", "unknown"), "status": "failed", "outputs": [{"kind": "error", "text": str(exc)[:500]}]})
finally:
    client.stop_channels()
    manager.shutdown_kernel(now=True)
