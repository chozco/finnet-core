//! What the shocks of a run do to each bank: what it loses, what it is left with and what it has to pay.
//!
//! It is the only thing that the rest knows about them, so another source of losses does not touch the channels.

use crate::contracts::{InstitutionBalance, InstitutionMarginSnapshot};
use crate::spec::{DepositCurrency, LossSize, ReserveRelease, Shock, Target};

/// One bank after the shocks and before it pays anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AfterShocks {
    /// What it loses at once.
    pub(crate) loss: f64,
    /// The public debt that it still has, at its value before the haircut.
    pub(crate) securities: f64,
    /// Part of `securities`.
    pub(crate) securities_at_cost: f64,
    /// How much of `securities` the central bank has to buy.
    pub(crate) puts: f64,
    /// What it can pay pesos with: cash, the reserves that are freed and the central bank's securities.
    pub(crate) pesos: f64,
    /// What it can pay dollars with: cash and the reserves that are freed.
    pub(crate) dollars: f64,
    pub(crate) withdrawn_pesos: f64,
    pub(crate) withdrawn_dollars: f64,
    /// The share of its interbank debt that is not renewed.
    pub(crate) cut: f64,
    /// The largest of the amounts that its cash and its withdrawals come from, to know what is only rounding.
    pub(crate) size: f64,
}

/// One per institution, in the order of the balance sheets.
///
/// Every shock is computed on the balance sheet before any of them. The ones on the same asset add up to that asset at
/// most, and nobody loses more than its external assets. Withdrawals add up to all the deposits of a currency at most, and
/// cuts, to the whole debt.
pub(crate) fn after_shocks(
    snapshot: &InstitutionMarginSnapshot,
    shocks: &[Shock],
    uses_puts: bool,
) -> Vec<AfterShocks> {
    let after = |institution: &InstitutionBalance| {
        let mut taken = Taken::default();
        for shock in shocks {
            taken.add(institution, shock);
        }
        taken.leave(institution, uses_puts)
    };
    snapshot.institutions.iter().map(after).collect()
}

/// How much of the deposits of a currency leave.
#[derive(Default)]
struct Withdrawal {
    fraction: f64,
    frees_all_reserves: bool,
}

impl Withdrawal {
    fn add(&mut self, fraction: f64, release: ReserveRelease) {
        self.fraction = (self.fraction + fraction).min(1.0);
        self.frees_all_reserves |= release == ReserveRelease::Full;
    }

    fn freed(&self, reserves: f64) -> f64 {
        if self.frees_all_reserves {
            reserves
        } else {
            self.fraction * reserves
        }
    }
}

/// What the shocks take from one institution, before any limit.
#[derive(Default)]
struct Taken {
    private_credit: f64,
    sovereign_securities: f64,
    public_sector_loans: f64,
    central_bank_securities: f64,
    /// From the external assets as a whole, without saying which.
    external_assets: f64,
    pesos: Withdrawal,
    dollars: Withdrawal,
    cut: f64,
}

impl Taken {
    fn add(&mut self, institution: &InstitutionBalance, shock: &Shock) {
        let is_hit = |target: &Target| match target {
            Target::All => true,
            Target::Group(name) => institution.institution_group == *name,
            Target::Institution(name) => institution.institution_id == *name,
        };
        match shock {
            Shock::ExternalAssetLoss { target, size } if is_hit(target) => {
                self.external_assets += match size {
                    LossSize::Fraction(fraction) => fraction * institution.external_assets,
                    LossSize::Amount(amount) => *amount,
                };
            }
            Shock::PrivateCreditLoss { target, fraction } if is_hit(target) => {
                self.private_credit += fraction * institution.private_credit;
            }
            Shock::SecurityHaircut {
                fraction,
                include_public_sector_loans,
            } => {
                self.sovereign_securities += fraction * institution.sovereign_securities;
                if *include_public_sector_loans {
                    self.public_sector_loans += fraction * institution.public_sector_loans;
                }
            }
            Shock::CentralBankHaircut { fraction } => {
                self.central_bank_securities += fraction * institution.central_bank_securities;
            }
            Shock::DepositWithdrawal {
                target,
                fraction,
                currency,
                reserve_release,
            } if is_hit(target) => {
                if *currency != DepositCurrency::Foreign {
                    self.pesos.add(*fraction, *reserve_release);
                }
                if *currency != DepositCurrency::Local {
                    self.dollars.add(*fraction, *reserve_release);
                }
            }
            Shock::InterbankFundingCut { target, fraction } if is_hit(target) => {
                self.cut = (self.cut + fraction).min(1.0);
            }
            // They miss this institution.
            Shock::ExternalAssetLoss { .. }
            | Shock::PrivateCreditLoss { .. }
            | Shock::DepositWithdrawal { .. }
            | Shock::InterbankFundingCut { .. } => {}
        }
    }

    fn leave(&self, institution: &InstitutionBalance, uses_puts: bool) -> AfterShocks {
        let credit = self.private_credit.min(institution.private_credit);
        let securities = self
            .sovereign_securities
            .min(institution.sovereign_securities);
        let loans = self
            .public_sector_loans
            .min(institution.public_sector_loans);
        let central_bank = self
            .central_bank_securities
            .min(institution.central_bank_securities);
        let all = credit + securities + loans + central_bank + self.external_assets;
        // A balance sheet may say -0.0.
        let loss = all.min(institution.external_assets) + 0.0;

        let liquid = institution.liquid_assets
            + (institution.sovereign_securities - securities)
            + (institution.central_bank_securities - central_bank);
        // The loss that does not say from which asset comes out of the rest first.
        let rest = institution.external_assets
            - institution.liquid_assets
            - institution.sovereign_securities
            - institution.central_bank_securities
            - credit
            - loans;
        let unnamed = loss - (credit + securities + loans + central_bank);
        let over = (unnamed - rest).max(0.0);
        let kept = if over > 0.0 && liquid > 0.0 {
            1.0 - (over / liquid).min(1.0)
        } else {
            1.0
        };

        let foreign_reserves = institution.foreign_currency_central_bank_reserves;
        let reserves = institution.central_bank_reserves - foreign_reserves;
        let foreign_cash = institution.foreign_currency_liquid_assets - foreign_reserves;
        let cash =
            institution.liquid_assets - institution.foreign_currency_liquid_assets - reserves;
        // The parts of a balance sheet add up except for rounding.
        let (cash, foreign_cash) = (cash.max(0.0), foreign_cash.max(0.0));
        let foreign_deposits = institution.foreign_currency_deposits;
        let left = kept * institution.sovereign_securities;
        AfterShocks {
            loss,
            securities: left,
            securities_at_cost: kept * institution.sovereign_securities_at_cost,
            puts: if uses_puts {
                institution.central_bank_puts.min(left)
            } else {
                0.0
            },
            pesos: kept
                * (cash
                    + self.pesos.freed(reserves)
                    + (institution.central_bank_securities - central_bank)),
            dollars: kept * (foreign_cash + self.dollars.freed(foreign_reserves)),
            withdrawn_pesos: self.pesos.fraction
                * (institution.external_deposits - foreign_deposits),
            withdrawn_dollars: self.dollars.fraction * foreign_deposits,
            cut: self.cut,
            size: institution.liquid_assets
                + institution.central_bank_securities
                + institution.external_deposits,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::SnapshotSource;
    use crate::hand_solved::assert_close;

    fn losses(snapshot: &InstitutionMarginSnapshot, shocks: &[Shock]) -> Vec<f64> {
        let after = after_shocks(snapshot, shocks, false).into_iter();
        after.map(|bank| bank.loss).collect()
    }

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
    fn ac_007_shocks_on_one_asset_take_that_asset_at_most() {
        let credit = |fraction| Shock::PrivateCreditLoss {
            target: Target::All,
            fraction,
        };
        let treasury = |fraction, include_public_sector_loans| Shock::SecurityHaircut {
            fraction,
            include_public_sector_loans,
        };
        let central_bank = |fraction| Shock::CentralBankHaircut { fraction };
        // U has 100: 30 of credit, 20 of public debt, 10 of loans to the public sector and 20 of the central bank.
        for (shocks, lost) in [
            (vec![credit(0.5), credit(0.25)], 22.5),
            (vec![credit(0.5), credit(0.5)], 30.0),
            (vec![credit(0.5), credit(0.75)], 30.0),
            (vec![treasury(0.5, false), treasury(0.75, false)], 20.0),
            (vec![treasury(0.5, true), treasury(0.75, true)], 30.0),
            // Each one has its own limit: 20 of the 25 of public debt, and 7.5 of the loans.
            (vec![treasury(0.5, false), treasury(0.75, true)], 27.5),
            (vec![central_bank(0.75), central_bank(0.75)], 20.0),
            // What one asset has left does not cover for another.
            (vec![credit(0.75), credit(0.75), central_bank(0.5)], 40.0),
        ] {
            assert_eq!(losses(&u_and_v(), &shocks)[0], lost, "{shocks:?}");
        }
        // A loss that does not say from which asset adds to them, up to all that it has.
        for (amount, lost) in [(60.0, 90.0), (70.0, 100.0), (71.0, 100.0)] {
            let target = Target::Institution("U".into());
            let shocks = [
                credit(0.75),
                credit(0.75),
                external(target, LossSize::Amount(amount)),
            ];
            assert_eq!(losses(&u_and_v(), &shocks), [lost, 20.0]);
        }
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

    /// M of case K1, with dollar deposits and puts too: 100 of assets, and 60 of them liquid.
    fn m_of_k1() -> InstitutionMarginSnapshot {
        let mut snapshot = snapshot(&[("M", "One", Holdings::default())]);
        let m = &mut snapshot.institutions[0];
        m.external_assets = 100.0;
        m.liquid_assets = 20.0;
        m.central_bank_reserves = 10.0;
        m.foreign_currency_liquid_assets = 4.0;
        m.foreign_currency_central_bank_reserves = 2.0;
        m.central_bank_securities = 10.0;
        m.sovereign_securities = 30.0;
        m.sovereign_securities_at_cost = 12.0;
        m.central_bank_puts = 25.0;
        m.external_deposits = 100.0;
        m.foreign_currency_deposits = 19.0;
        snapshot
    }

    fn loss_of(amount: f64) -> Shock {
        external(Target::Institution("M".into()), LossSize::Amount(amount))
    }

    fn withdrawal(fraction: f64, currency: DepositCurrency, release: ReserveRelease) -> Shock {
        Shock::DepositWithdrawal {
            target: Target::All,
            fraction,
            currency,
            reserve_release: release,
        }
    }

    fn after(shocks: &[Shock]) -> AfterShocks {
        after_shocks(&m_of_k1(), shocks, true).remove(0)
    }

    #[test]
    fn ac_002_k1_takes_a_quarter_of_everything_liquid() {
        use DepositCurrency::All;
        // 40 come out of the rest, and 15 of the 60 that are liquid.
        let shocks = [loss_of(55.0), withdrawal(0.5, All, ReserveRelease::Full)];
        let m = after(&shocks);
        assert_eq!(m.loss, 55.0);
        assert_eq!((m.securities, m.securities_at_cost), (22.5, 9.0));
        assert_eq!(m.puts, 22.5);
        // Free pesos, reserves and the central bank's: 8, 8 and 10. Dollars: 2 and 2.
        assert_eq!((m.pesos, m.dollars), (19.5, 3.0));
        assert_eq!((m.withdrawn_pesos, m.withdrawn_dollars), (40.5, 9.5));
        // All of it.
        let nothing = after(&[loss_of(100.0), shocks[1].clone()]);
        assert_eq!((nothing.securities, nothing.puts), (0.0, 0.0));
        assert_eq!((nothing.pesos, nothing.dollars), (0.0, 0.0));
    }

    #[test]
    fn ac_002_a_loss_of_exactly_the_rest_takes_nothing_liquid() {
        let m = after(&[loss_of(40.0)]);
        assert_eq!((m.securities, m.pesos, m.dollars), (30.0, 18.0, 2.0));
        let m = after(&[loss_of(46.0)]);
        assert_eq!((m.securities, m.dollars), (27.0, 1.8));
        assert!((m.pesos - 16.2).abs() < 1e-12);
    }

    #[test]
    fn ac_002_the_other_shocks_come_first() {
        // The haircuts leave 20 + 15 + 5 liquid. Of the loss of 50, 40 come out of the rest and 10 of those 40.
        let haircut = Shock::SecurityHaircut {
            fraction: 0.5,
            include_public_sector_loans: false,
        };
        let central_bank = Shock::CentralBankHaircut { fraction: 0.5 };
        let m = after(&[loss_of(50.0), haircut.clone(), central_bank]);
        assert_eq!(m.loss, 70.0);
        // At the value before the haircut.
        assert_eq!((m.securities, m.securities_at_cost), (22.5, 9.0));
        assert_eq!((m.pesos, m.dollars), (0.75 * 13.0, 1.5));
        // Credit is part of the rest.
        let mut snapshot = m_of_k1();
        snapshot.institutions[0].private_credit = 40.0;
        let credit = Shock::PrivateCreditLoss {
            target: Target::All,
            fraction: 0.5,
        };
        let m = after_shocks(&snapshot, &[loss_of(26.0), credit], true).remove(0);
        assert_eq!((m.loss, m.securities), (46.0, 27.0));
    }

    #[test]
    fn ac_003_reserves_are_freed_in_their_currency() {
        use DepositCurrency::{All, Foreign, Local};
        use ReserveRelease::{Full, Proportional};
        for (currency, release, pesos, dollars) in [
            (Local, Proportional, 20.0, 2.0),
            (Foreign, Proportional, 18.0, 2.5),
            (All, Proportional, 20.0, 2.5),
            (Local, Full, 26.0, 2.0),
            (Foreign, Full, 18.0, 4.0),
            (All, Full, 26.0, 4.0),
        ] {
            let m = after(&[withdrawal(0.25, currency, release)]);
            assert_eq!(
                (m.pesos, m.dollars),
                (pesos, dollars),
                "{currency:?} {release:?}"
            );
            let (local, foreign) = (currency != Foreign, currency != Local);
            assert_eq!(m.withdrawn_pesos, if local { 20.25 } else { 0.0 });
            assert_eq!(m.withdrawn_dollars, if foreign { 4.75 } else { 0.0 });
        }
    }

    #[test]
    fn ac_003_a_cut_frees_no_reserves() {
        let target = Target::All;
        let m = after(&[Shock::InterbankFundingCut {
            target,
            fraction: 0.25,
        }]);
        assert_eq!((m.pesos, m.dollars, m.cut), (18.0, 2.0, 0.25));
        assert_eq!((m.withdrawn_pesos, m.withdrawn_dollars), (0.0, 0.0));
    }

    #[test]
    fn ac_004_fractions_add_up_to_one_at_most() {
        use DepositCurrency::{All, Local};
        use ReserveRelease::{Full, Proportional};
        let cut = |fraction| Shock::InterbankFundingCut {
            target: Target::All,
            fraction,
        };
        for (first, second, sum) in [(0.25, 0.5, 0.75), (0.5, 0.5, 1.0), (0.75, 0.5, 1.0)] {
            let m = after(&[
                withdrawal(first, Local, Proportional),
                withdrawal(second, All, Proportional),
                cut(first),
                cut(second),
            ]);
            assert_eq!(m.withdrawn_pesos, 81.0 * sum);
            assert_eq!(m.withdrawn_dollars, 19.0 * second);
            assert_eq!((m.pesos, m.cut), (18.0 + 8.0 * sum, sum));
        }
        // One that frees everything is enough.
        let m = after(&[
            withdrawal(0.25, Local, Full),
            withdrawal(0.25, Local, Proportional),
        ]);
        assert_eq!((m.pesos, m.withdrawn_pesos), (26.0, 40.5));
    }

    #[test]
    fn ac_004_only_the_target_is_hit() {
        let mut snapshot = m_of_k1();
        snapshot.institutions.push(snapshot.institutions[0].clone());
        snapshot.institutions[1].institution_id = "N".into();
        let target = Target::Institution("N".into());
        let cut = Shock::InterbankFundingCut {
            target: target.clone(),
            fraction: 1.0,
        };
        let leaves = Shock::DepositWithdrawal {
            target,
            fraction: 1.0,
            currency: DepositCurrency::All,
            reserve_release: ReserveRelease::Full,
        };
        let banks = after_shocks(&snapshot, &[cut, leaves], true);
        assert_eq!((banks[0].cut, banks[0].withdrawn_pesos), (0.0, 0.0));
        assert_eq!((banks[1].cut, banks[1].withdrawn_pesos), (1.0, 81.0));
    }

    #[test]
    fn ac_006_the_puts_are_not_more_than_the_securities() {
        let mut snapshot = m_of_k1();
        for (puts, used) in [(25.0, 25.0), (30.0, 30.0), (31.0, 30.0)] {
            snapshot.institutions[0].central_bank_puts = puts;
            assert_eq!(after_shocks(&snapshot, &[], true)[0].puts, used);
            assert_eq!(after_shocks(&snapshot, &[], false)[0].puts, 0.0);
        }
    }

    #[test]
    fn ac_002_the_loans_to_the_public_sector_are_part_of_the_rest() {
        let mut snapshot = m_of_k1();
        snapshot.institutions[0].public_sector_loans = 40.0;
        let haircut = Shock::SecurityHaircut {
            fraction: 0.5,
            include_public_sector_loans: true,
        };
        // 20 of the loans are left, so 9 of the 29 come out of the 45 that are liquid.
        let m = after_shocks(&snapshot, &[loss_of(29.0), haircut], true).remove(0);
        assert_eq!((m.loss, m.securities), (64.0, 24.0));
    }

    #[test]
    fn the_size_is_the_one_of_the_cash_and_the_deposits() {
        // 20 of cash, 10 of the central bank's securities and 100 of deposits.
        assert_eq!(after(&[]).size, 130.0);
    }
}
