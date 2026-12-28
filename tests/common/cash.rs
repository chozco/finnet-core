//! The two shocks that take out cash.

use serde_json::{json, Value};

/// This part of the deposits of everybody, in both currencies.
pub fn withdrawal(fraction: f64) -> Value {
    json!({
        "type": "deposit_withdrawal",
        "target": {"scope": "all"},
        "fraction": fraction,
        "currency": "all",
        "reserve_release": "proportional"
    })
}

pub fn cut(fraction: f64) -> Value {
    json!({"type": "interbank_funding_cut", "target": {"scope": "all"}, "fraction": fraction})
}
