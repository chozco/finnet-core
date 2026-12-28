"""Stress tests of interbank networks, from the engine in Rust."""

__version__: str

class FinnetError(Exception):
    """Why there is no summary."""

    code: str
    """The one of the contract, such as `UNKNOWN_TARGET`."""
    message: str

def run(snapshot: bytes, spec: bytes | str) -> str:
    """Run a stress test on the balance sheets of a system.

    `snapshot` is an InstitutionMarginSnapshot 1.1, in the bytes of its file: the summary carries their fingerprint.
    `spec` is a StressSpec 1.1. Both are JSON, and so is the EnsembleContagionSummary 1.1 that comes back.

    Raises FinnetError if there is no summary, and RuntimeError in a process forked from one that already ran it: with
    `multiprocessing`, use "spawn" or "forkserver".
    """
