use crate::contracts::{ContagionOutcome, NodeShock};
use crate::graph::DirectedObligationGraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DebtRankState {
    Undistressed,
    Distressed,
    Inactive,
}

/// Computes Eisenberg-Noe (2001) clearing payments with senior external deposits
/// and Battiston et al. (2012) continuous DebtRank stress propagation on the same graph.
pub fn run_stress_cascade(
    graph: &DirectedObligationGraph,
    shocks: &[NodeShock],
    max_iters: usize,
    tol: f64,
) -> ContagionOutcome {
    let n = graph.n;
    let mut shocked_assets = graph.external_assets.clone();
    for s in shocks {
        if s.node_index < n {
            shocked_assets[s.node_index] = (shocked_assets[s.node_index] - s.external_asset_loss).max(0.0);
        }
    }

    // 1. Eisenberg & Noe (2001) fixed-point clearing vector p*
    let p_bar: Vec<f64> = (0..n).map(|i| graph.total_interbank_liability(i)).collect();
    let mut pi = vec![0.0_f64; n * n];
    for i in 0..n {
        if p_bar[i] > 0.0 {
            for j in 0..n {
                pi[i * n + j] = graph.liability(i, j) / p_bar[i];
            }
        }
    }

    let mut p = p_bar.clone();
    for _ in 0..max_iters {
        let mut diff = 0.0_f64;
        let mut next_p = vec![0.0_f64; n];
        for i in 0..n {
            let interbank_inflow: f64 = (0..n).map(|k| p[k] * pi[k * n + i]).sum();
            let available_after_senior = (shocked_assets[i] + interbank_inflow - graph.senior_deposits[i]).max(0.0);
            next_p[i] = p_bar[i].min(available_after_senior);
            diff = diff.max((next_p[i] - p[i]).abs());
        }
        p = next_p;
        if diff <= tol {
            break;
        }
    }

    let mut defaulted_count = 0;
    let mut total_shortfall = 0.0;
    for i in 0..n {
        let inflow: f64 = (0..n).map(|k| p[k] * pi[k * n + i]).sum();
        let net_worth = shocked_assets[i] + inflow - graph.senior_deposits[i] - p_bar[i];
        if net_worth < -tol {
            defaulted_count += 1;
            total_shortfall += -net_worth;
        }
    }

    // 2. Battiston et al. (2012) continuous DebtRank propagation
    let equity = graph.initial_equity();
    let mut w = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in 0..n {
            // Exposure of creditor j to debtor i is L_{ij}
            let exp_j_to_i = graph.liability(i, j);
            if exp_j_to_i > 0.0 {
                w[i * n + j] = if equity[j] > 0.0 {
                    (exp_j_to_i / equity[j]).min(1.0)
                } else {
                    1.0
                };
            }
        }
    }

    let mut h = vec![0.0_f64; n];
    let mut states = vec![DebtRankState::Undistressed; n];
    for s in shocks {
        if s.node_index < n && s.external_asset_loss > 0.0 {
            let e = equity[s.node_index];
            h[s.node_index] = if e > 0.0 {
                (s.external_asset_loss / e).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if h[s.node_index] > 0.0 {
                states[s.node_index] = DebtRankState::Distressed;
            }
        }
    }

    for _ in 0..n {
        let active: Vec<usize> = (0..n)
            .filter(|&i| states[i] == DebtRankState::Distressed)
            .collect();
        if active.is_empty() {
            break;
        }
        let mut next_h = h.clone();
        for j in 0..n {
            if states[j] != DebtRankState::Inactive {
                let delta: f64 = active.iter().map(|&i| w[i * n + j] * h[i]).sum();
                if delta > 0.0 {
                    next_h[j] = (h[j] + delta).min(1.0);
                }
            }
        }
        for &i in &active {
            states[i] = DebtRankState::Inactive;
        }
        for j in 0..n {
            if states[j] == DebtRankState::Undistressed && next_h[j] > 0.0 {
                states[j] = DebtRankState::Distressed;
            }
        }
        h = next_h;
    }

    let total_positive_equity: f64 = equity.iter().map(|&e| e.max(0.0)).sum();
    let system_debtrank_loss_ratio = if total_positive_equity > 0.0 {
        (0..n).map(|i| h[i] * equity[i].max(0.0)).sum::<f64>() / total_positive_equity
    } else {
        0.0
    };

    ContagionOutcome {
        clearing_payments: p,
        defaulted_count,
        total_shortfall,
        debtrank_stress: h,
        system_debtrank_loss_ratio,
    }
}
