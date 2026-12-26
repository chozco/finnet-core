# `finnet-core`

Deterministic Rust engine for systemic risk analysis, partial-data interbank network reconstruction, and contagion stress testing over directed weighted financial graphs.

**Status:** under construction, nothing published yet. It works as a Rust library; the command line and the Python bindings are not usable yet.

## Scope

- **`graph`**: Directed weighted obligation graphs $G = (V, E, L)$ and balance-sheet invariants.
- **`reconstruct`**: The dense network that meets every institution's totals (RAS / Maximum Entropy), returned with its measured error. A network that cannot exist, or that did not reach its totals, is an error that says why. The difference between what was borrowed and lent goes to an explicit external node.
- **`contagion`**: Eisenberg-Noe (2001) simultaneous clearing vector $p^*$ with senior deposit priority, and Battiston et al. (2012) continuous pre-default DebtRank propagation.
- **`contracts`** and **`snapshot`**: `InstitutionMarginSnapshot` 1.0, the balance sheets of a system on one date, read from JSON and validated; and the first `StressSpec` and `ContagionOutcome` types.

## Example

```rust
use finnet_core::reconstruct::{reconstruct_dense, Margins, ReconstructionError};

fn main() -> Result<(), ReconstructionError> {
    // What three banks owe, and what they are owed. Nobody publishes who owes whom.
    let margins = Margins::new(vec![20.0, 15.0, 0.0], vec![0.0, 20.0, 15.0])?;
    let network = reconstruct_dense(&margins, 1e-9, 1_000)?;
    assert_eq!(network.liabilities[1], 20.0); // the first bank owes 20 to the second
    Ok(())
}
```

## Quick Verification

```powershell
cargo test
```

## License & Citation

Licensed under the **Apache License, Version 2.0** (see [`LICENSE`](LICENSE)).  
Redistributions in source or binary form must retain the attribution notices in [`NOTICE`](NOTICE) per Section 4(d) of the License.  
If you use or build upon this software in research, benchmarks, or derivative tools, please cite it using the metadata in [`CITATION.cff`](CITATION.cff).
