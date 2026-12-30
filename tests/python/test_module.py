"""User story 3 of plan 005: the module, from its wheel.

    maturin build --release --out dist
    pytest tests/python          in an environment with the wheel, pytest and jsonschema

The program of the command line is looked for in target/, or where FINNET_CLI says.
"""

import ast
import hashlib
import importlib.metadata
import importlib.resources
import inspect
import json
import multiprocessing
import os
import pickle
import re
import subprocess
import threading
import time
from pathlib import Path

import finnet_core
import pytest
from finnet_core import FinnetError
from jsonschema import Draft202012Validator
from referencing import Registry, Resource

ROOT = Path(__file__).parents[2]
FIXTURES = ROOT / "tests" / "fixtures"
SNAPSHOT = FIXTURES / "institution-margin-snapshot.example.json"
SPECS = sorted(FIXTURES.glob("stress-spec*.example.json"))
LOSS = FIXTURES / "stress-spec.example.json"


def command_line() -> Path:
    if "FINNET_CLI" in os.environ:
        return Path(os.environ["FINNET_CLI"])
    name = "finnet-cli.exe" if os.name == "nt" else "finnet-cli"
    built = [ROOT / "target" / kind / name for kind in ("release", "debug")]
    built = [path for path in built if path.exists()]
    assert built, "build it with `cargo build --release`, or set FINNET_CLI"
    return max(built, key=lambda path: path.stat().st_mtime)


def every_shock() -> bytes:
    """The six of the contract at once, on the balance sheets of the example."""
    everybody = {"scope": "all"}
    spec = json.loads((FIXTURES / "stress-spec-quita-y-retiro.example.json").read_bytes())
    spec["shocks"] = [
        {"type": "external_asset_loss", "target": everybody, "fraction": 0.012345678901234567},
        {"type": "private_credit_loss", "target": everybody, "fraction": 0.1},
        {"type": "security_haircut", "fraction": 0.1, "include_public_sector_loans": True},
        {"type": "central_bank_haircut", "fraction": 0.1},
        {
            "type": "deposit_withdrawal",
            "target": {"scope": "group", "institution_group": "Sintético"},
            "fraction": 0.1,
            "currency": "all",
            "reserve_release": "full",
        },
        {"type": "interbank_funding_cut", "target": everybody, "fraction": 0.5},
    ]
    return json.dumps(spec, ensure_ascii=False).encode()


def test_ac_004_the_summaries_are_valid():
    schemas = {
        name: json.loads((FIXTURES / f"{name}.schema.json").read_bytes())
        for name in ("ensemble-contagion-summary", "stress-spec")
    }
    named = ((f"{name}.schema.json", Resource.from_contents(schema)) for name, schema in schemas.items())
    validator = Draft202012Validator(
        schemas["ensemble-contagion-summary"], registry=Registry().with_resources(named)
    )
    assert len(SPECS) == 3
    for spec in [path.read_bytes() for path in SPECS] + [every_shock()]:
        summary = json.loads(finnet_core.run(SNAPSHOT.read_bytes(), spec))
        assert [error.message for error in validator.iter_errors(summary)] == []
        assert summary["snapshot"]["sha256"] == hashlib.sha256(SNAPSHOT.read_bytes()).hexdigest()
        assert summary["spec"] == json.loads(spec)
    # The validator does look.
    del summary["spec"]["seed"]
    assert not validator.is_valid(summary)


def test_ac_012_the_same_bytes_as_the_command_line():
    for spec in [path.read_bytes() for path in SPECS] + [every_shock()]:
        summary = finnet_core.run(SNAPSHOT.read_bytes(), spec)
        assert type(summary) is str
        done = subprocess.run(
            [command_line(), "--snapshot", SNAPSHOT], input=spec, capture_output=True, check=True
        )
        assert done.stdout == summary.encode() + b"\n"


def test_ac_013_the_types():
    snapshot, spec = SNAPSHOT.read_bytes(), LOSS.read_bytes()
    assert finnet_core.run(snapshot, spec.decode()) == finnet_core.run(snapshot, spec)
    assert finnet_core.run(spec=spec, snapshot=snapshot) == finnet_core.run(snapshot, spec)
    for wrong in (snapshot.decode(), bytearray(snapshot), json.loads(snapshot), list(snapshot), None):
        with pytest.raises(TypeError, match=f"snapshot must be bytes, not {type(wrong).__name__}"):
            finnet_core.run(wrong, spec)
    for wrong in (bytearray(spec), json.loads(spec), list(spec), None, LOSS):
        with pytest.raises(TypeError, match=f"spec must be bytes or str, not {type(wrong).__name__}"):
            finnet_core.run(snapshot, wrong)


def error_of(snapshot: bytes, spec: bytes | str) -> FinnetError:
    with pytest.raises(FinnetError) as raised:
        finnet_core.run(snapshot, spec)
    return raised.value


def test_ac_014_the_error_has_code_and_message():
    spec = json.loads(LOSS.read_bytes())
    spec["shocks"][0]["target"]["institution_id"] = "Ñandú"
    for error, code, message in [
        (error_of(b"{", "{}"), "SCHEMA_INVALID", "snapshot: document: "),
        (error_of(SNAPSHOT.read_bytes(), "{}"), "SCHEMA_INVALID", "spec: schema_version: is missing"),
        (error_of(SNAPSHOT.read_bytes(), json.dumps(spec)), "UNKNOWN_TARGET", "spec: Ñandú"),
    ]:
        assert (type(error.code), type(error.message)) == (str, str)
        assert error.code == code
        assert error.message.startswith(message)
        assert str(error) == error.message
        assert isinstance(error, Exception)
    # Half of a character is not UTF-8, and Python lets a text have it.
    error = error_of(SNAPSHOT.read_bytes(), "\ud800")
    assert (error.code, error.message) == ("SCHEMA_INVALID", "spec: document: is not UTF-8")
    # And the balance sheets go first.
    assert error_of(b"{", "\ud800").message.startswith("snapshot: ")


def test_ac_014_it_survives_pickle():
    error = error_of(SNAPSHOT.read_bytes(), "{}")
    other = pickle.loads(pickle.dumps(error))
    assert type(other) is FinnetError
    assert (other.code, other.message, str(other)) == (error.code, error.message, str(error))


def test_ac_015_other_threads_keep_working():
    spec = json.loads(LOSS.read_bytes())
    spec["ensemble_size"] = 500_000
    done = []
    engine = threading.Thread(target=lambda: done.append(finnet_core.run(SNAPSHOT.read_bytes(), json.dumps(spec))))
    engine.start()
    steps = 0
    while engine.is_alive():
        time.sleep(0.0002)
        steps += 1
    # With the lock taken, this thread would only get to move at the start and at the end.
    assert done
    assert steps > 20


def run_the_example(results):
    try:
        results.put(json.loads(finnet_core.run(SNAPSHOT.read_bytes(), LOSS.read_bytes()))["flags"])
    except RuntimeError as error:
        results.put(str(error))


@pytest.mark.parametrize("method", multiprocessing.get_all_start_methods())
def test_another_process_runs_or_says_why_not(method):
    """The threads of the engine are not copied by `fork`. It has to be an error, and not a wait without an end."""
    finnet_core.run(SNAPSHOT.read_bytes(), LOSS.read_bytes())
    context = multiprocessing.get_context(method)
    results = context.Queue()
    process = context.Process(target=run_the_example, args=(results,))
    process.start()
    result = results.get(timeout=60)
    process.join()
    if method == "fork":
        assert "spawn" in result
    else:
        assert result == []


def test_ac_016_the_pyi_says_what_there_is():
    package = importlib.resources.files("finnet_core")
    assert (package / "py.typed").is_file()
    stub = ast.parse((package / "__init__.pyi").read_text("utf-8"))
    assert ast.dump(stub) == ast.dump(ast.parse((ROOT / "finnet_core.pyi").read_text("utf-8")))
    declared = {node.name: node for node in stub.body if isinstance(node, ast.FunctionDef | ast.ClassDef)}
    variables = {node.target.id for node in stub.body if isinstance(node, ast.AnnAssign)}
    # The package also shows the library that it is made of, with its same name.
    public = {name for name in dir(finnet_core) if not name.startswith("_")} - {"finnet_core"}
    assert public == set(declared)
    assert variables == {"__version__"}
    arguments = [argument.arg for argument in declared["run"].args.args]
    assert list(inspect.signature(finnet_core.run).parameters) == arguments
    signature = ast.unparse(declared["run"]).splitlines()[0]
    assert signature == "def run(snapshot: bytes, spec: bytes | str) -> str:"
    # The types that `test_ac_014_the_error_has_code_and_message` finds in it.
    of_the_error = [ast.unparse(node) for node in declared["FinnetError"].body if isinstance(node, ast.AnnAssign)]
    assert of_the_error == ["code: str", "message: str"]
    attributes = {node.target.id for node in declared["FinnetError"].body if isinstance(node, ast.AnnAssign)}
    assert attributes == set(vars(error_of(b"{", "{}")))


def test_ac_017_the_version_is_the_one_of_the_manifest():
    manifest = (ROOT / "Cargo.toml").read_text("utf-8")
    version = re.search(r'^version = "(.+)"$', manifest, re.MULTILINE)[1]
    pep440_version = re.sub(r"-rc\.(\d+)$", r"rc\1", version)
    assert finnet_core.__version__ == version
    assert importlib.metadata.version("finnet-core") == pep440_version
    summary = json.loads(finnet_core.run(SNAPSHOT.read_bytes(), LOSS.read_bytes()))
    assert summary["engine_version"] == version
    said = subprocess.run([command_line(), "--version"], capture_output=True, check=True, text=True)
    assert said.stdout == f"finnet-cli {version}\n"


def _assert_reference_close(found, expected, path="summary"):
    if isinstance(expected, bool) or expected is None or isinstance(expected, str):
        assert found == expected, f"{path}: {found!r} != {expected!r}"
    elif isinstance(expected, int):
        assert type(found) is int, f"{path}: expected int, got {type(found)}"
        assert found == expected, f"{path}: {found!r} != {expected!r}"
    elif isinstance(expected, float):
        assert isinstance(found, int | float), f"{path}: expected float, got {type(found)}"
        assert not isinstance(found, bool), f"{path}: unexpected bool"
        limit = 1e-7 if ".convergence." in path else 1e-12
        assert abs(found - expected) <= limit, f"{path}: {found} != {expected} (limit {limit})"
    elif isinstance(expected, list):
        assert isinstance(found, list), f"{path}: expected list, got {type(found)}"
        assert len(found) == len(expected), f"{path}: length {len(found)} != {len(expected)}"
        for idx, (f_item, e_item) in enumerate(zip(found, expected)):
            _assert_reference_close(f_item, e_item, f"{path}[{idx}]")
    elif isinstance(expected, dict):
        assert isinstance(found, dict), f"{path}: expected dict, got {type(found)}"
        assert list(found.keys()) == list(expected.keys()), f"{path}: key mismatch"
        for key, e_val in expected.items():
            _assert_reference_close(found[key], e_val, f"{path}.{key}")
    else:
        raise AssertionError(f"unexpected type at {path}: {type(expected)}")


def test_plan_010_ac_004_every_shock_matches_reference_across_platforms():
    expected = json.loads((FIXTURES / "every-shock-summary.reference.json").read_bytes())
    expected["engine_version"] = finnet_core.__version__
    snap = SNAPSHOT.read_bytes().replace(b"\r\n", b"\n")
    found = json.loads(finnet_core.run(snap, every_shock()))
    _assert_reference_close(found, expected)


def test_ec_002_a_byte_order_mark_counts_in_the_fingerprint():
    marked = b"\xef\xbb\xbf" + SNAPSHOT.read_bytes()
    summary = json.loads(finnet_core.run(marked, "\ufeff" + LOSS.read_text("utf-8")))
    assert summary["snapshot"]["sha256"] == hashlib.sha256(marked).hexdigest()
