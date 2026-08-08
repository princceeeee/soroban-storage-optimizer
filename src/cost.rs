//! Rough, illustrative fee modeling for the storage-type anti-pattern.
//!
//! IMPORTANT: Soroban resource fees are network-config-driven (see
//! stellar-protocol CAP-0066's per-KB write fee formula:
//! `write_fee = ceil(write_bytes * feeWrite1KB / 1024)`) and are refined per
//! ledger, not fixed forever. The constants below are deliberately
//! order-of-magnitude, illustrative stand-ins for that formula so this tool
//! can show *directionally correct, relative* before/after comparisons ("this
//! gets worse as your user count grows" vs "this stays flat"). They are not a
//! substitute for `stellar contract simulate` / the RPC `simulateTransaction`
//! method, which returns the live, authoritative resource fee for a given
//! transaction. Always confirm real costs there before relying on exact
//! numbers.

/// Illustrative per-KB ledger write fee, in stroops. (1 XLM = 10,000,000 stroops.)
pub const FEE_WRITE_1KB_STROOPS: u64 = 3_100;
/// Illustrative per-KB ledger read fee, in stroops.
pub const FEE_READ_1KB_STROOPS: u64 = 1_000;
/// Illustrative flat overhead (bytes) for the instance storage ledger entry
/// itself (contract metadata, WASM ref, etc.) before any of the contract's
/// own instance-storage data is added.
pub const INSTANCE_BASE_OVERHEAD_BYTES: u64 = 256;
/// Illustrative rent cost of one persistent-entry TTL extension bump for a
/// small entry, amortized per bump, in stroops.
pub const PERSISTENT_TTL_BUMP_STROOPS: u64 = 2_000;

fn ceil_div(a: u64, b: u64) -> u64 {
    (a + b - 1) / b
}

#[derive(Debug, Clone)]
pub struct CostEstimate {
    pub label: String,
    pub entry_bytes: u64,
    pub read_fee_stroops: u64,
    pub write_fee_stroops: u64,
    pub rent_fee_stroops: u64,
}

impl CostEstimate {
    pub fn total_stroops(&self) -> u64 {
        self.read_fee_stroops + self.write_fee_stroops + self.rent_fee_stroops
    }

    pub fn total_xlm(&self) -> f64 {
        self.total_stroops() as f64 / 10_000_000.0
    }
}

/// Estimates the marginal ledger I/O cost of a single `set()` call that
/// touches this key, once `entry_count` distinct keyed entries have
/// accumulated under this data key variant.
///
/// - "before" (instance storage): the call must read + rewrite the *entire*
///   instance entry, which holds all `entry_count` keyed sub-entries plus
///   base overhead -- cost scales with total contract usage, not just this
///   call.
/// - "after" (persistent storage): the call only touches this one key's own
///   ledger entry, plus a periodic TTL bump -- cost is flat regardless of
///   how many other users the contract has.
pub fn estimate_storage_type_fix(entry_count: u64, avg_entry_bytes: u64) -> (CostEstimate, CostEstimate) {
    let instance_total_bytes = INSTANCE_BASE_OVERHEAD_BYTES + entry_count * avg_entry_bytes;
    let before = CostEstimate {
        label: format!("instance() storage, {entry_count} accumulated keyed entries"),
        entry_bytes: instance_total_bytes,
        read_fee_stroops: ceil_div(instance_total_bytes, 1024) * FEE_READ_1KB_STROOPS,
        write_fee_stroops: ceil_div(instance_total_bytes, 1024) * FEE_WRITE_1KB_STROOPS,
        // Instance storage shares the contract instance's TTL, so there's no
        // separate per-entry rent bump -- that's exactly why it's tempting to
        // (mis)use for keyed data, and exactly why it silently bloats.
        rent_fee_stroops: 0,
    };

    let after = CostEstimate {
        label: "persistent() storage, this key's own entry".to_string(),
        entry_bytes: avg_entry_bytes,
        read_fee_stroops: ceil_div(avg_entry_bytes, 1024) * FEE_READ_1KB_STROOPS,
        write_fee_stroops: ceil_div(avg_entry_bytes, 1024) * FEE_WRITE_1KB_STROOPS,
        rent_fee_stroops: PERSISTENT_TTL_BUMP_STROOPS,
    };

    (before, after)
}

pub fn format_report(entry_count: u64, avg_entry_bytes: u64) -> String {
    let (before, after) = estimate_storage_type_fix(entry_count, avg_entry_bytes);
    let mut out = String::new();
    out.push_str("Estimated cost of ONE more `set()` call on this key (illustrative, see cost.rs docs):\n\n");
    out.push_str(&format!(
        "  {:<45} {:>12} stroops (~{:.7} XLM)\n",
        format!("before -- {}", before.label),
        before.total_stroops(),
        before.total_xlm()
    ));
    out.push_str(&format!(
        "  {:<45} {:>12} stroops (~{:.7} XLM)\n",
        format!("after  -- {}", after.label),
        after.total_stroops(),
        after.total_xlm()
    ));
    if before.total_stroops() > after.total_stroops() {
        let saved = before.total_stroops() - after.total_stroops();
        let pct = 100.0 * saved as f64 / before.total_stroops().max(1) as f64;
        out.push_str(&format!(
            "  -> ~{saved} stroops ({pct:.1}%) cheaper per call, and this gap widens as more users join --\n     the \"before\" cost is O(n) in total users, the \"after\" cost is O(1).\n"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_cost_grows_with_entry_count_persistent_does_not() {
        let (before_10, after_10) = estimate_storage_type_fix(10, 64);
        let (before_10000, after_10000) = estimate_storage_type_fix(10_000, 64);
        assert!(before_10000.total_stroops() > before_10.total_stroops());
        assert_eq!(after_10000.total_stroops(), after_10.total_stroops());
    }
}
