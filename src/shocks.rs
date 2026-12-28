//! What each bank loses because of the shocks of a run.
//!
//! It is the only thing that the channels know about them, so another source of losses does not touch the channels.

use crate::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use crate::spec::{LossSize, Shock, Target};

/// One loss per institution, in the order of the balance sheets.
///
/// Every shock is computed on the balance sheet before any of them. They add up, and nobody loses more than its external
/// assets.
pub(crate) fn losses(snapshot: &InstitutionMarginSnapshot, shocks: &[Shock]) -> Vec<f64> {
    let loss = |institution: &InstitutionBalance| {
        let all: f64 = shocks.iter().map(|shock| taken(institution, shock)).sum();
        // The sum of an empty list is -0.0.
        all.min(institution.external_assets) + 0.0
    };
    snapshot.institutions.iter().map(loss).collect()
}

fn taken(institution: &InstitutionBalance, shock: &Shock) -> f64 {
    let is_hit = |target: &Target| match target {
        Target::All => true,
        Target::Group(name) => institution.institution_group == *name,
        Target::Institution(name) => institution.institution_id == *name,
    };
    match shock {
        Shock::ExternalAssetLoss { target, size } if is_hit(target) => match size {
            LossSize::Fraction(fraction) => fraction * institution.external_assets,
            LossSize::Amount(amount) => *amount,
        },
        Shock::PrivateCreditLoss { target, fraction } if is_hit(target) => {
            fraction * institution.private_credit
        }
        Shock::SecurityHaircut {
            fraction,
            include_public_sector_loans,
        } => {
            let loans = if *include_public_sector_loans {
                institution.public_sector_loans
            } else {
                0.0
            };
            fraction * (institution.sovereign_securities + loans)
        }
        Shock::CentralBankHaircut { fraction } => fraction * institution.central_bank_securities,
        // They miss this institution.
        Shock::ExternalAssetLoss { .. } | Shock::PrivateCreditLoss { .. } => 0.0,
        // They take out cash and not value. No run gets here with one of them yet.
        Shock::DepositWithdrawal { .. } | Shock::InterbankFundingCut { .. } => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::SnapshotSource;
    use crate::hand_solved::assert_close;

    /// What the shocks look at. The rest is 0, and nobody here checks that it adds up.
    #[derive(Default)]
    struct Holdings {
        assets: f64,
        securities: f64,
        central_bank: f64,
        credit: f64,
        loans: f64,
    }

    fn snapshot(banks: &[(&str, &str, Holdings)]) -> InstitutionMarginSnapshot {
        let institution = |(id, group, holdings): &(&str, &str, Holdings)| InstitutionBalance {
            institution_id: id.to_string(),
            institution_group: group.to_string(),
            external_assets: holdings.assets,
            interbank_assets_total: 0.0,
            external_deposits: 0.0,
            other_liabilities: 0.0,
            interbank_liabilities_total: 0.0,
            equity: 0.0,
            liquid_assets: 0.0,
            sovereign_securities: holdings.securities,
            central_bank_securities: holdings.central_bank,
            private_credit: holdings.credit,
            public_sector_loans: holdings.loans,
            central_bank_reserves: 0.0,
            foreign_currency_liquid_assets: 0.0,
            foreign_currency_central_bank_reserves: 0.0,
            foreign_currency_deposits: 0.0,
            sovereign_securities_at_cost: 0.0,
            central_bank_puts: 0.0,
        };
        InstitutionMarginSnapshot {
            schema_version: "1.1".into(),
            period_date: "2026-10-31".into(),
            currency: "ARS".into(),
            amount_unit: 1,
            identity_tolerance: 0.0,
            source: SnapshotSource {
                name: "invented".into(),
                reference: "none".into(),
                retrieved_on: "2026-12-27".into(),
                sha256: "0".repeat(64),
            },
            institutions: banks.iter().map(institution).collect(),
        }
    }

    /// U and V of section E of the hand-solved cases.
    fn u_and_v() -> InstitutionMarginSnapshot {
        let u = Holdings {
            assets: 100.0,
            securities: 20.0,
            central_bank: 20.0,
            credit: 30.0,
            loans: 10.0,
        };
        let v = Holdings {
            assets: 50.0,
            securities: 20.0,
            credit: 20.0,
            ..Holdings::default()
        };
        snapshot(&[("U", "One", u), ("V", "Two", v)])
    }

    fn external(target: Target, size: LossSize) -> Shock {
        Shock::ExternalAssetLoss { target, size }
    }

    #[test]
    fn ac_006_the_losses_of_e1_e2_and_e2_bis() {
        let credit = Shock::PrivateCreditLoss {
            target: Target::All,
            fraction: 1.0 / 3.0,
        };
        assert_close("E1", &losses(&u_and_v(), &[credit]), &[10.0, 20.0 / 3.0]);
        for (include_public_sector_loans, expected) in [(true, [17.5, 5.0]), (false, [15.0, 5.0])] {
            let treasury = Shock::SecurityHaircut {
                fraction: 0.25,
                include_public_sector_loans,
            };
            let central_bank = Shock::CentralBankHaircut { fraction: 0.5 };
            assert_eq!(losses(&u_and_v(), &[treasury, central_bank]), expected);
        }
    }

    #[test]
    fn ac_006_each_haircut_reaches_only_its_debtor() {
        let treasury = Shock::SecurityHaircut {
            fraction: 1.0,
            include_public_sector_loans: false,
        };
        assert_eq!(losses(&u_and_v(), &[treasury]), [20.0, 20.0]);
        let central_bank = Shock::CentralBankHaircut { fraction: 1.0 };
        assert_eq!(losses(&u_and_v(), &[central_bank]), [20.0, 0.0]);
    }

    #[test]
    fn ac_007_shocks_add_up_on_the_first_balance_sheet() {
        let half = external(Target::All, LossSize::Fraction(0.5));
        // One after the other they would take 75 %.
        assert_eq!(losses(&u_and_v(), &[half.clone(), half]), [100.0, 50.0]);
    }

    #[test]
    fn ac_007_nobody_loses_more_than_it_has() {
        // W of case E3: 10 of assets, 5 of them credit.
        let w = || Holdings {
            assets: 10.0,
            credit: 5.0,
            ..Holdings::default()
        };
        let mut snapshot = snapshot(&[("W", "One", w()), ("X", "One", w())]);
        // What others owe it is not part of what it can lose here.
        snapshot.institutions[0].equity = 100.0;
        let credit = Shock::PrivateCreditLoss {
            target: Target::Institution("W".into()),
            fraction: 1.0,
        };
        for (amount, lost) in [(10.0, 10.0), (5.5, 10.0), (5.0, 10.0), (4.5, 9.5)] {
            let loss = external(Target::Institution("W".into()), LossSize::Amount(amount));
            assert_eq!(losses(&snapshot, &[loss, credit.clone()]), [lost, 0.0]);
        }
    }

    #[test]
    fn ac_008_one_bank_one_group_or_all() {
        let of = |assets: f64| Holdings {
            assets,
            credit: assets / 2.0,
            ..Holdings::default()
        };
        let snapshot = snapshot(&[
            ("A", "One", of(8.0)),
            ("B", "Two", of(4.0)),
            ("C", "One", of(2.0)),
        ]);
        for (target, assets) in [
            (Target::All, [4.0, 2.0, 1.0]),
            (Target::Group("One".into()), [4.0, 0.0, 1.0]),
            (Target::Institution("B".into()), [0.0, 2.0, 0.0]),
        ] {
            let fraction = LossSize::Fraction(0.5);
            assert_eq!(
                losses(&snapshot, &[external(target.clone(), fraction)]),
                assets
            );
            let credit = Shock::PrivateCreditLoss {
                target,
                fraction: 1.0,
            };
            assert_eq!(losses(&snapshot, &[credit]), assets);
        }
    }

    #[test]
    fn what_takes_out_cash_takes_no_value() {
        let target = Target::All;
        let fraction = 1.0;
        let cut = Shock::InterbankFundingCut { target, fraction };
        assert_eq!(losses(&u_and_v(), &[cut]), [0.0, 0.0]);
    }

    #[test]
    fn ec_001_no_shocks_no_loss() {
        let losses = losses(&u_and_v(), &[]);
        assert_eq!(losses, [0.0, 0.0]);
        assert!(losses.iter().all(|loss| loss.is_sign_positive()));
    }
}
