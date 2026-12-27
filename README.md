# `finnet-core`

Deterministic Rust engine for systemic risk analysis, partial-data interbank network reconstruction, and contagion stress testing over directed weighted financial graphs.

**Status:** under construction, nothing published yet. It works as a Rust library; the command line and the Python bindings are not usable yet.

## Scope

- **`graph`**: Directed weighted obligation graphs $G = (V, E, L)$ and balance-sheet invariants.
- **`reconstruct`**: The dense network that meets every institution's totals (RAS / Maximum Entropy), returned with its measured error: each institution is judged by its own totals. A network that cannot exist, or that did not reach its totals, is an error that says why. The difference between what was borrowed and lent goes to an explicit external node.
- **`ensemble`**: Many sparse networks that all meet the same totals, each one drawn from its own random stream (ChaCha8), and a summary of what they look like. The same seed gives the same bits with any number of threads, for the same binary on the same machine.
- **`contagion`**: Eisenberg-Noe (2001) simultaneous clearing vector $p^*$ with senior deposit priority, and Battiston et al. (2012) continuous pre-default DebtRank propagation.
- **`contracts`** and **`snapshot`**: `InstitutionMarginSnapshot` 1.1, the balance sheets of a system on one date, read from JSON and validated; and the first `StressSpec` and `ContagionOutcome` types.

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

Who owes whom is not known, so a result should come from many possible networks and not from one:

```rust
use finnet_core::ensemble::{NetworkMethod, NetworkSampler, NetworkSettings};
use finnet_core::reconstruct::{Margins, ReconstructionError};

fn main() -> Result<(), ReconstructionError> {
    let margins = Margins::new(vec![9.0, 6.0, 0.0, 5.0], vec![2.0, 3.0, 8.0, 7.0])?;
    let method = NetworkMethod::Sparse { target_density: 0.5 }; // 6 of the 12 pairs of banks
    let settings = NetworkSettings { seed: 42, ensemble_size: 1_000, method, tolerance: 1e-9, max_iterations: 200 };
    let links = NetworkSampler::new(&margins, settings)?.run(|_, network| network.shape.links);
    assert!(links.iter().all(|links| *links == Ok(6)));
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
