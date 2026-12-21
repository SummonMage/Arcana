//! Phase 6 slice — *Creator Monetization*.
//!
//! A sales transaction ledger with double-entry bookkeeping: checkout →
//! capture → settle → refund, amounts in integer cents. Every operation
//! writes balanced entries, so [`Ledger::balance`] proves the ledger
//! reconciles at every step — and a refunded transaction nets to zero for
//! every account.
//!
//! Acceptance criterion (PLAN.md, phase 6): *test transactions reconcile
//! from checkout to refund*.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A sales transaction id.
pub type TransactionId = String;

/// Accounts money moves between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Account {
    /// The buyer.
    Buyer,
    /// The creator (seller).
    Creator,
    /// The platform: holds escrow at checkout, keeps the fee at settle.
    Platform,
}

/// Why an entry exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Memo {
    /// The buyer was charged at checkout.
    Checkout,
    /// The creator was paid at settle.
    Payout,
    /// The buyer was refunded.
    Refund,
    /// A payout was clawed back at refund (both sides: creator −net,
    /// platform +net).
    Clawback,
}

/// One ledger entry: a signed amount (in cents) for one account of one
/// transaction. Entries always come in balanced groups; the sum of all
/// entries is zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The transaction this entry belongs to.
    pub transaction: TransactionId,
    /// The account affected.
    pub account: Account,
    /// Signed amount in cents: positive credits the account, negative
    /// debits it.
    pub amount_cents: i64,
    /// Why this entry exists.
    pub memo: Memo,
}

/// Lifecycle state of a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Checked out: the buyer paid into platform escrow.
    CheckedOut,
    /// Captured: the charge is confirmed, awaiting settle.
    Captured,
    /// Settled: the creator was paid and the platform kept its fee.
    Settled,
    /// Refunded: the transaction fully reversed.
    Refunded,
}

/// The fee split of a transaction: gross, platform fee and creator net.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Split {
    /// Gross charged amount, in cents.
    pub gross_cents: u64,
    /// Platform fee (floor of `gross * fee_bps / 10_000`), in cents.
    pub platform_fee_cents: u64,
    /// Creator net (`gross - platform_fee`), in cents.
    pub creator_net_cents: u64,
}

/// Errors from the ledger.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum LedgerError {
    /// No transaction with this id.
    #[error("unknown transaction {0:?}")]
    Unknown(TransactionId),
    /// The requested transition is not allowed from the current state.
    #[error("transaction {transaction:?} cannot {action} from state {from:?}")]
    InvalidTransition {
        /// The transaction at fault.
        transaction: TransactionId,
        /// The attempted action (`"capture"`, `"settle"` or `"refund"`).
        action: &'static str,
        /// The state the transaction is actually in.
        from: State,
    },
    /// The fee exceeds 100%.
    #[error("fee {0} bps exceeds 100% (10_000 bps)")]
    FeeTooHigh(u32),
    /// A transaction with this id already exists.
    #[error("transaction {0:?} already exists")]
    Duplicate(TransactionId),
}

/// A transaction as recorded by the ledger.
#[derive(Debug, Clone, Copy)]
struct Transaction {
    gross_cents: u64,
    fee_bps: u32,
    state: State,
}

/// The sales ledger: a transaction lifecycle (checkout → capture → settle →
/// refund) with double-entry bookkeeping. Every operation writes balanced
/// entries; [`Ledger::balance`] proves the ledger reconciles.
///
/// Money flow per transaction:
///
/// - **checkout**: Buyer −gross, Platform +gross (escrow).
/// - **capture**: no money moves; the charge is confirmed.
/// - **settle**: Platform −net, Creator +net (the platform keeps the fee).
/// - **refund**: Buyer +gross, Platform −gross, Creator −net, Platform
///   +net (the payout is clawed back from both sides) — every account nets
///   to zero.
#[derive(Debug, Default)]
pub struct Ledger {
    /// Transactions by id.
    transactions: BTreeMap<TransactionId, Transaction>,
    /// All ledger entries, in write order.
    entries: Vec<Entry>,
}

impl Ledger {
    /// Create an empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// The fee split of a transaction.
    pub fn split(&self, id: &str) -> Result<Split, LedgerError> {
        let txn = self
            .transactions
            .get(id)
            .ok_or_else(|| LedgerError::Unknown(id.to_string()))?;
        let fee = txn.gross_cents * u64::from(txn.fee_bps) / 10_000;
        Ok(Split {
            gross_cents: txn.gross_cents,
            platform_fee_cents: fee,
            creator_net_cents: txn.gross_cents - fee,
        })
    }

    /// The current lifecycle state of a transaction, if any.
    pub fn state(&self, id: &str) -> Option<State> {
        self.transactions.get(id).map(|t| t.state)
    }

    /// All entries of a transaction, in write order.
    pub fn entries_for(&self, id: &str) -> Result<Vec<&Entry>, LedgerError> {
        if !self.transactions.contains_key(id) {
            return Err(LedgerError::Unknown(id.to_string()));
        }
        Ok(self
            .entries
            .iter()
            .filter(|e| e.transaction == id)
            .collect())
    }

    /// Checkout `gross_cents` at `fee_bps` basis points (1 bp = 0.01%). The
    /// buyer is charged and the funds are held by the platform (escrow).
    /// State: none → [`State::CheckedOut`].
    ///
    /// Entries: Buyer −gross ([`Memo::Checkout`]), Platform +gross.
    ///
    /// Fails if the id is already used or the fee exceeds 100%. Returns the
    /// transaction's [`Split`].
    pub fn checkout(
        &mut self,
        id: impl Into<TransactionId>,
        gross_cents: u64,
        fee_bps: u32,
    ) -> Result<Split, LedgerError> {
        let id = id.into();
        if fee_bps > 10_000 {
            return Err(LedgerError::FeeTooHigh(fee_bps));
        }
        if self.transactions.contains_key(&id) {
            return Err(LedgerError::Duplicate(id));
        }
        self.transactions.insert(
            id.clone(),
            Transaction {
                gross_cents,
                fee_bps,
                state: State::CheckedOut,
            },
        );
        self.push(Entry {
            transaction: id.clone(),
            account: Account::Buyer,
            amount_cents: -(gross_cents as i64),
            memo: Memo::Checkout,
        });
        self.push(Entry {
            transaction: id.clone(),
            account: Account::Platform,
            amount_cents: gross_cents as i64,
            memo: Memo::Checkout,
        });
        self.split(&id)
    }

    /// Capture a checkout: [`State::CheckedOut`] → [`State::Captured`]. No
    /// money moves; the charge is confirmed. Returns the [`Split`].
    pub fn capture(&mut self, id: &str) -> Result<Split, LedgerError> {
        let txn = self
            .transactions
            .get_mut(id)
            .ok_or_else(|| LedgerError::Unknown(id.to_string()))?;
        if txn.state != State::CheckedOut {
            return Err(LedgerError::InvalidTransition {
                transaction: id.to_string(),
                action: "capture",
                from: txn.state,
            });
        }
        txn.state = State::Captured;
        self.split(id)
    }

    /// Settle a captured transaction: [`State::Captured`] →
    /// [`State::Settled`]. The creator is paid their net; the platform keeps
    /// the fee.
    ///
    /// Entries: Platform −net ([`Memo::Payout`]), Creator +net. Returns the
    /// [`Split`].
    pub fn settle(&mut self, id: &str) -> Result<Split, LedgerError> {
        let split = self.split(id)?;
        {
            let txn = self
                .transactions
                .get_mut(id)
                .ok_or_else(|| LedgerError::Unknown(id.to_string()))?;
            if txn.state != State::Captured {
                return Err(LedgerError::InvalidTransition {
                    transaction: id.to_string(),
                    action: "settle",
                    from: txn.state,
                });
            }
            txn.state = State::Settled;
        }
        let net = split.creator_net_cents as i64;
        self.push(Entry {
            transaction: id.to_string(),
            account: Account::Platform,
            amount_cents: -net,
            memo: Memo::Payout,
        });
        self.push(Entry {
            transaction: id.to_string(),
            account: Account::Creator,
            amount_cents: net,
            memo: Memo::Payout,
        });
        Ok(split)
    }

    /// Refund a transaction: any non-refunded state → [`State::Refunded`].
    ///
    /// - From [`State::Settled`]: full reversal — Buyer +gross, Platform
    ///   −gross, Creator −net, Platform +net (the payout is clawed back
    ///   from both sides).
    /// - From [`State::CheckedOut`] or [`State::Captured`]: only the escrow
    ///   reverses — Buyer +gross, Platform −gross.
    ///
    /// Returns the [`Split`]. A fully refunded transaction nets to zero for
    /// every account.
    pub fn refund(&mut self, id: &str) -> Result<Split, LedgerError> {
        let state = self
            .transactions
            .get(id)
            .map(|t| t.state)
            .ok_or_else(|| LedgerError::Unknown(id.to_string()))?;
        if state == State::Refunded {
            return Err(LedgerError::InvalidTransition {
                transaction: id.to_string(),
                action: "refund",
                from: state,
            });
        }
        let split = self.split(id)?;

        if state == State::Settled {
            let net = split.creator_net_cents as i64;
            let gross = split.gross_cents as i64;
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Buyer,
                amount_cents: gross,
                memo: Memo::Refund,
            });
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Platform,
                amount_cents: -gross,
                memo: Memo::Refund,
            });
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Creator,
                amount_cents: -net,
                memo: Memo::Clawback,
            });
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Platform,
                amount_cents: net,
                memo: Memo::Clawback,
            });
        } else {
            let gross = split.gross_cents as i64;
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Buyer,
                amount_cents: gross,
                memo: Memo::Refund,
            });
            self.push(Entry {
                transaction: id.to_string(),
                account: Account::Platform,
                amount_cents: -gross,
                memo: Memo::Refund,
            });
        }

        if let Some(txn) = self.transactions.get_mut(id) {
            txn.state = State::Refunded;
        }
        Ok(split)
    }

    /// The sum of every entry: zero when the ledger reconciles (it always
    /// does — each operation writes balanced entries).
    pub fn balance(&self) -> i64 {
        self.entries.iter().map(|e| e.amount_cents).sum()
    }

    /// The net balance of one account across all transactions, in cents.
    pub fn account_balance(&self, account: Account) -> i64 {
        self.entries
            .iter()
            .filter(|e| e.account == account)
            .map(|e| e.amount_cents)
            .sum()
    }

    /// The net of one account for one transaction, in cents.
    pub fn net_for(&self, account: Account, transaction: &str) -> i64 {
        self.entries
            .iter()
            .filter(|e| e.account == account && e.transaction == transaction)
            .map(|e| e.amount_cents)
            .sum()
    }

    fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acceptance criterion: *test transactions reconcile from checkout to
    /// refund* — the ledger balances across the full lifecycle, and a
    /// refunded transaction nets to zero.
    #[test]
    fn transactions_reconcile_from_checkout_to_refund() {
        let mut ledger = Ledger::new();

        // Checkout: 10.00 at 5% fee → 0.50 fee, 9.50 creator net.
        let split = ledger.checkout("ticket", 1_000, 500).unwrap();
        assert_eq!(
            split,
            Split {
                gross_cents: 1_000,
                platform_fee_cents: 50,
                creator_net_cents: 950,
            }
        );
        assert_eq!(ledger.state("ticket"), Some(State::CheckedOut));
        assert_eq!(ledger.balance(), 0); // escrow: buyer −1000, platform +1000

        // Capture: no money moves.
        ledger.capture("ticket").unwrap();
        assert_eq!(ledger.state("ticket"), Some(State::Captured));
        assert_eq!(ledger.balance(), 0);

        // Settle: creator paid 9.50, platform keeps 0.50.
        ledger.settle("ticket").unwrap();
        assert_eq!(ledger.state("ticket"), Some(State::Settled));
        assert_eq!(ledger.account_balance(Account::Creator), 950);
        assert_eq!(ledger.account_balance(Account::Platform), 50);
        assert_eq!(ledger.account_balance(Account::Buyer), -1_000);
        assert_eq!(ledger.balance(), 0);

        // Refund: full reversal — every account nets to zero.
        ledger.refund("ticket").unwrap();
        assert_eq!(ledger.state("ticket"), Some(State::Refunded));
        assert_eq!(ledger.balance(), 0);
        assert_eq!(ledger.net_for(Account::Buyer, "ticket"), 0);
        assert_eq!(ledger.net_for(Account::Creator, "ticket"), 0);
        assert_eq!(ledger.net_for(Account::Platform, "ticket"), 0);
        assert_eq!(ledger.account_balance(Account::Buyer), 0);
        assert_eq!(ledger.account_balance(Account::Creator), 0);
        assert_eq!(ledger.account_balance(Account::Platform), 0);

        // The entry trail is complete and auditable.
        let entries = ledger.entries_for("ticket").unwrap();
        let memos: Vec<Memo> = entries.iter().map(|e| e.memo).collect();
        assert_eq!(
            memos,
            vec![
                Memo::Checkout,
                Memo::Checkout,
                Memo::Payout,
                Memo::Payout,
                Memo::Refund,
                Memo::Refund,
                Memo::Clawback,
                Memo::Clawback,
            ]
        );
    }

    /// A refund before settle only reverses the escrow; the creator was
    /// never paid, so nothing is clawed back.
    #[test]
    fn refund_before_settle_reverses_escrow_only() {
        let mut ledger = Ledger::new();
        ledger.checkout("t", 500, 0).unwrap();
        ledger.capture("t").unwrap();
        ledger.refund("t").unwrap();
        assert_eq!(ledger.state("t"), Some(State::Refunded));
        assert_eq!(ledger.balance(), 0);
        assert_eq!(ledger.account_balance(Account::Creator), 0);

        // A second refund is rejected.
        assert_eq!(
            ledger.refund("t"),
            Err(LedgerError::InvalidTransition {
                transaction: "t".to_string(),
                action: "refund",
                from: State::Refunded,
            })
        );
    }

    /// Edge cases: invalid transitions, unknown transactions, duplicate ids
    /// and fee bounds.
    #[test]
    fn ledger_edge_cases() {
        let mut ledger = Ledger::new();

        assert_eq!(
            ledger.capture("nope"),
            Err(LedgerError::Unknown("nope".to_string()))
        );
        assert_eq!(ledger.state("nope"), None);
        assert_eq!(
            ledger.entries_for("nope"),
            Err(LedgerError::Unknown("nope".to_string()))
        );

        // Settling before capturing is rejected.
        ledger.checkout("t", 100, 0).unwrap();
        assert_eq!(
            ledger.settle("t"),
            Err(LedgerError::InvalidTransition {
                transaction: "t".to_string(),
                action: "settle",
                from: State::CheckedOut,
            })
        );
        // Capturing twice is rejected.
        ledger.capture("t").unwrap();
        assert_eq!(
            ledger.capture("t"),
            Err(LedgerError::InvalidTransition {
                transaction: "t".to_string(),
                action: "capture",
                from: State::Captured,
            })
        );

        // Duplicate checkout ids are rejected; fees above 100% too.
        assert_eq!(
            ledger.checkout("t", 100, 0),
            Err(LedgerError::Duplicate("t".to_string()))
        );
        assert_eq!(
            ledger.checkout("u", 100, 10_001),
            Err(LedgerError::FeeTooHigh(10_001))
        );

        // Fee rounding floors: 999 at 333 bps → 33 fee, 966 net.
        let mut ledger = Ledger::new();
        let split = ledger.checkout("round", 999, 333).unwrap();
        assert_eq!(split.platform_fee_cents, 33);
        assert_eq!(split.creator_net_cents, 966);
        assert_eq!(ledger.balance(), 0);
    }

    /// Several transactions in flight reconcile together.
    #[test]
    fn multiple_transactions_reconcile() {
        let mut ledger = Ledger::new();
        ledger.checkout("a", 1_000, 500).unwrap();
        ledger.checkout("b", 2_000, 1_000).unwrap();
        ledger.capture("a").unwrap();
        ledger.capture("b").unwrap();
        ledger.settle("a").unwrap();
        ledger.settle("b").unwrap();
        ledger.refund("b").unwrap();

        assert_eq!(ledger.balance(), 0);
        // Only transaction `a` settled: creator holds its net (950).
        assert_eq!(ledger.account_balance(Account::Creator), 950);
        // Platform: +50 fee from `a`; `b` fully reversed.
        assert_eq!(ledger.account_balance(Account::Platform), 50);
        // Buyer: −1000 for `a`, 0 net for `b`.
        assert_eq!(ledger.account_balance(Account::Buyer), -1_000);
    }
}
