use finnet_core::contagion::run_stress_cascade;
use finnet_core::contracts::NodeShock;
use finnet_core::graph::DirectedObligationGraph;

fn build_three_bank_chain() -> DirectedObligationGraph {
    // Chain: B1 owes 20 to B2; B2 owes 15 to B3.
    // Equities: E1 = 5, E2 = 7, E3 = 10.
    let external_assets = vec![100.0, 100.0, 100.0];
    let senior_deposits = vec![75.0, 98.0, 105.0];
    let liabilities = vec![
        0.0, 20.0, 0.0, // B1 -> B2 (20)
        0.0, 0.0, 15.0, // B2 -> B3 (15)
        0.0, 0.0, 0.0,  // B3 owes nobody
    ];
    DirectedObligationGraph::new(external_assets, senior_deposits, liabilities).unwrap()
}

#[test]
fn large_shock_triggers_eisenberg_noe_cascade() {
    let g = build_three_bank_chain();
    let eq = g.initial_equity();
    assert_eq!(eq, vec![5.0, 7.0, 10.0]);

    // External loss of 15 on B1 wipes B1 (pays 10/20 to B2), causing B2 to lose 10 > E2=7 (pays 12/15 to B3), B3 survives.
    let out = run_stress_cascade(
        &g,
        &[NodeShock {
            node_index: 0,
            external_asset_loss: 15.0,
        }],
        100,
        1e-9,
    );
    assert_eq!(out.defaulted_count, 2);
    assert!((out.clearing_payments[0] - 10.0).abs() < 1e-6);
    assert!((out.clearing_payments[1] - 12.0).abs() < 1e-6);
}

#[test]
fn pre_default_shock_detected_by_debtrank_when_clearing_shows_zero_defaults() {
    let g = build_three_bank_chain();
    // External loss of 4 on B1 leaves E1 = 1 > 0: zero legal defaults, but 80% stress propagates across the chain.
    let out = run_stress_cascade(
        &g,
        &[NodeShock {
            node_index: 0,
            external_asset_loss: 4.0,
        }],
        100,
        1e-9,
    );
    assert_eq!(out.defaulted_count, 0);
    assert!((out.debtrank_stress[0] - 0.80).abs() < 1e-6);
    assert!((out.debtrank_stress[1] - 0.80).abs() < 1e-6);
    assert!((out.debtrank_stress[2] - 0.80).abs() < 1e-6);
}
