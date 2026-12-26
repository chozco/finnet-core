# `finnet-core`

Deterministic Rust engine (with optional `PyO3` Python bindings and JSON CLI) for systemic risk analysis, partial-data interbank network reconstruction, and contagion stress testing over directed weighted financial graphs.

## Scope

- **`graph`**: Directed weighted obligation graphs $G = (V, E, L)$ and balance-sheet invariants.
- **`reconstruct`**: Ensemble reconstruction of missing bilateral exposures from row/column balance-sheet totals (RAS / Maximum Entropy and sparse density-constrained Monte Carlo bootstrapping).
- **`contagion`**: Eisenberg-Noe (2001) simultaneous clearing vector $p^*$ with senior deposit priority, Battiston et al. (2012) continuous pre-default DebtRank propagation, and common-asset fire-sale amplification.
- **`contracts`**: Typed, versioned `StressSpec` and `ContagionOutcome` payloads shared with `finnet-analytics` and `finnet-agent`.

## Quick Verification

```powershell
cargo test
```

To build native Python bindings inside a virtual environment:

```powershell
maturin develop --release
```

## License & Citation

Licensed under the **Apache License, Version 2.0** (see [`LICENSE`](LICENSE)).  
Redistributions in source or binary form must retain the attribution notices in [`NOTICE`](NOTICE) per Section 4(d) of the License.  
If you use or build upon this software in research, benchmarks, or derivative tools, please cite it using the metadata in [`CITATION.cff`](CITATION.cff).
