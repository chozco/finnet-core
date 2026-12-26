/// Reconstructs a zero-diagonal bilateral obligation matrix `L_{ij}` matching row totals
/// (`liabilities_margin`, what `i` owes) and column totals (`assets_margin`, what `j` is owed)
/// via iterative proportional fitting (RAS / Maximum Entropy baseline).
pub fn reconstruct_ras_maxent(
    liabilities_margin: &[f64],
    assets_margin: &[f64],
    max_iters: usize,
    tol: f64,
) -> Vec<f64> {
    let n = liabilities_margin.len();
    assert_eq!(n, assets_margin.len(), "margin vectors must have same length");
    let mut mat = vec![1.0_f64; n * n];
    for i in 0..n {
        mat[i * n + i] = 0.0;
        if liabilities_margin[i] <= 0.0 {
            for j in 0..n {
                mat[i * n + j] = 0.0;
            }
        }
        if assets_margin[i] <= 0.0 {
            for r in 0..n {
                mat[r * n + i] = 0.0;
            }
        }
    }

    for _ in 0..max_iters {
        let mut max_err = 0.0_f64;
        // Row scaling
        for i in 0..n {
            let row_sum: f64 = mat[i * n..(i + 1) * n].iter().sum();
            if row_sum > 0.0 {
                let factor = liabilities_margin[i] / row_sum;
                max_err = max_err.max((row_sum - liabilities_margin[i]).abs());
                for j in 0..n {
                    mat[i * n + j] *= factor;
                }
            }
        }
        // Column scaling
        for j in 0..n {
            let col_sum: f64 = (0..n).map(|i| mat[i * n + j]).sum();
            if col_sum > 0.0 {
                let factor = assets_margin[j] / col_sum;
                max_err = max_err.max((col_sum - assets_margin[j]).abs());
                for i in 0..n {
                    mat[i * n + j] *= factor;
                }
            }
        }
        if max_err <= tol {
            break;
        }
    }
    mat
}
