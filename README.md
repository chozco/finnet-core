# `finnet-core`

Deterministic Rust engine for systemic risk analysis, partial-data interbank network reconstruction, and contagion stress testing over directed weighted financial graphs. It runs from a terminal (`finnet-cli`), from Python (`finnet_core`), and as a Rust library (`finnet_core`).

## Installation

```bash
# Python (precompiled abi3 wheels for Linux, macOS, and Windows on Python >= 3.12)
pip install finnet-core

# Rust library
cargo add finnet-core

# Standalone CLI binary
cargo install finnet-core --bin finnet-cli
```

## Scope

The crate has three modules, and each one uses only the ones before it. The names of every day are also at its root.

**`contract`**, what goes in and what comes out:

- `InstitutionMarginSnapshot` 1.1, the balance sheets of a system on one date, read from JSON and validated.
- `StressSpec` 1.1, what defines a run, read from JSON and validated. Its six shocks are losses on external assets, private credit, public debt and central bank debt, deposit withdrawals, and cuts of interbank funding.
- `EnsembleContagionSummary` 1.1, the result.

**`reconstruction`**, who may owe whom:

- The dense network that meets every institution's totals (RAS / Maximum Entropy), returned with its measured error: each institution is judged by its own totals. A network that cannot exist, or that did not reach its totals, is an error that says why. The difference between what was borrowed and lent goes to an explicit external node.
- Many sparse networks that all meet the same totals, each one drawn from its own random stream (ChaCha8), and a summary of what they look like. The same seed gives the same bits with any number of threads, for the same binary on the same platform. Across operating systems and CPU architectures (Linux, Windows, macOS on `x86_64` and `ARM64`), floating-point rounding in transcendental functions introduces differences on the order of `1e-16` without changing institution counts or defaults; research outputs should cite both the package version and the platform.

**`contagion`**, what a shock does:

- A run on every network of the ensemble. Each bank gets one loss from the shocks. If deposits leave or interbank funding is cut, the banks without enough cash sell public debt, its price falls and everybody who holds it loses. On what is left, Eisenberg-Noe (2001) clearing, with deposits first, says who stops paying; DebtRank as of Bardoscia et al. (2015) says how much equity the network destroys on top. What was already broken before the shock is taken out. The result is a range over the networks, for the system and for groups of at least three banks with equity.

**`report`**, a function at the root: from the two documents to the whole `EnsembleContagionSummary` 1.1, with the exact run, the SHA-256 of the balance sheets and the version of the engine. The command line and Python only call this.

## From a terminal

```powershell
finnet-cli --snapshot balances.json --spec run.json --output summary.json
```

In a Unix shell the run and the summary can also go through the standard input and output:

```bash
finnet-cli --snapshot balances.json < run.json > summary.json
```

**In PowerShell use the three files.** There `<` is an error, and a pipe can change the accents, so the name of a group may not be found.

## From Python

```python
from pathlib import Path

import finnet_core

try:
    summary = finnet_core.run(Path("balances.json").read_bytes(), Path("run.json").read_bytes())
except finnet_core.FinnetError as error:
    print(error.code, error.message)
```

The balance sheets are `bytes`, because the summary carries the fingerprint of the file as it is. The run is `bytes` or `str`. What comes back is a `str` with JSON, the same bytes that the command line writes. The engine uses every core by itself. If you run it from several processes, start them with `"spawn"` or `"forkserver"`: one made with `fork`, the default in Linux up to Python 3.13, does not have its threads, and it is an error.

For local development from a source checkout, `maturin develop --release` installs the extension in the active environment.

## When there is no summary

The command line writes one line of JSON in the error output, `{"code": …, "message": …}`, and its exit code is 1. Python raises `FinnetError`, with `code` and `message`.

| Code | When |
|---|---|
| `SCHEMA_INVALID`, `IDENTITY_MISMATCH`, `HOLDINGS_EXCEED_ASSETS`, `PART_EXCEEDS_TOTAL`, `DUPLICATE_INSTITUTION` | the balance sheets are wrong, and the message starts with `snapshot:` |
| `SCHEMA_INVALID`, `DATE_MISMATCH`, `UNKNOWN_TARGET`, `IMPACT_OUT_OF_RANGE` | the run is wrong, and the message starts with `spec:` |
| `INFEASIBLE` | no network can meet the totals of the balance sheets |
| `NO_RESULT` | no network gave a result |
| `CLI_USAGE` | the options of the command line, or an output that is one of the documents |
| `IO_ERROR` | a file, or the standard input or output, cannot be read or written |

## From Rust

```rust
use finnet_core::reconstruction::{reconstruct_dense, Margins, ReconstructionError};

fn main() -> Result<(), ReconstructionError> {
    // What three banks owe, and what they are owed. Nobody publishes who owes whom.
    let margins = Margins::new(vec![20.0, 15.0, 0.0], vec![0.0, 20.0, 15.0])?;
    let network = reconstruct_dense(&margins, 1e-9, 1_000)?;
    assert_eq!(network.liabilities[1], 20.0); // the first bank owes 20 to the second
    Ok(())
}
```

Who owes whom is not known, so a result should come from many possible networks and not from one:

```rust
use finnet_core::contract::NetworkMethod;
use finnet_core::reconstruction::{Margins, NetworkSampler, NetworkSettings, ReconstructionError};

fn main() -> Result<(), ReconstructionError> {
    let margins = Margins::new(vec![9.0, 6.0, 0.0, 5.0], vec![2.0, 3.0, 8.0, 7.0])?;
    let method = NetworkMethod::Sparse { target_density: 0.5 }; // 6 of the 12 pairs of banks
    let settings = NetworkSettings { seed: 42, ensemble_size: 1_000, method, tolerance: 1e-9, max_iterations: 200 };
    let links = NetworkSampler::new(&margins, settings)?.run(|_, network| network.shape.links);
    assert!(links.iter().all(|links| *links == Ok(6)));
    Ok(())
}
```

A shock on those balance sheets, and what the networks do with it:

```rust
use std::fs::read_to_string;

use finnet_core::{InstitutionMarginSnapshot, StressRun, StressSpec};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Three banks in a chain: the first owes 20 to the second, and the second owes 15 to the third.
    let snapshot = InstitutionMarginSnapshot::from_json(&read_to_string("tests/fixtures/institution-margin-snapshot.example.json")?)?;
    // The first one loses 4 of its 5 of equity.
    let spec = StressSpec::from_json(&read_to_string("tests/fixtures/stress-spec.example.json")?)?;
    let summary = StressRun::new(&snapshot, &spec)?.run()?;
    assert_eq!(summary.contagion.defaults.median, 0.0); // everybody still pays
    assert!(summary.direct.initial_loss_ratio < 0.2); // 4 of 22
    assert!(summary.contagion.debtrank_ratio.median > 0.7); // and the network adds 17
    Ok(())
}
```

What if 18 % of the deposits in pesos leave and public debt loses a quarter of its value?

```rust
use std::fs::read_to_string;

use finnet_core::{InstitutionMarginSnapshot, StressRun, StressSpec};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = InstitutionMarginSnapshot::from_json(&read_to_string("tests/fixtures/institution-margin-snapshot.example.json")?)?;
    // The price falls 30 % if everything is sold.
    let spec = StressSpec::from_json(&read_to_string("tests/fixtures/stress-spec-quita-y-retiro.example.json")?)?;
    let summary = StressRun::new(&snapshot, &spec)?.run()?;
    // The banks sell a third of their public debt, and its price falls a tenth more.
    assert!((summary.liquidity.price_change.median + 0.1).abs() < 1e-9);
    // The haircut takes 34 % of the equity, the sales 10 % and the network 48 %.
    assert!((summary.direct.initial_loss_ratio - 0.34).abs() < 0.01);
    assert!((summary.liquidity.fire_sale_loss_ratio.median - 0.10).abs() < 0.01);
    assert!((summary.contagion.debtrank_ratio.median - 0.48).abs() < 0.01);
    Ok(())
}
```

Nobody has measured how far that price falls in Argentina, so **a result with sales has to be read with several impacts**. And the balance sheets do not say the currency of each security: a withdrawal in dollars supposes that any of them can be sold for dollars, which is optimistic.

## Quick Verification

```powershell
cargo test
cargo build --release
maturin build --release --out dist
python -m pytest tests\python    # in an environment with the wheel, pytest and jsonschema
```

`cargo test --features python` also compiles the module. In Linux it needs the development files of Python (`python3-dev`).

## License & Citation

Licensed under the **Apache License, Version 2.0** (see [`LICENSE`](https://github.com/chozco/finnet-core/blob/main/LICENSE)).  
Redistributions in source or binary form must retain the attribution notices in [`NOTICE`](https://github.com/chozco/finnet-core/blob/main/NOTICE) per Section 4(d) of the License.  
If you use or build upon this software in research, benchmarks, or derivative tools, please cite it using the metadata in [`CITATION.cff`](https://github.com/chozco/finnet-core/blob/main/CITATION.cff).
