#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, Address, Env, Vec};

// Added by soroban-storage-optimizer: TTL tuning constants for the
// persistent-storage conversion below. Tune these to your contract's actual
// access patterns -- see https://developers.stellar.org/docs/build/guides/storage
const PERSISTENT_BUMP_AMOUNT: u32 = 518_400; // ~30 days at 5s ledger close time
const PERSISTENT_LIFETIME_THRESHOLD: u32 = 501_120; // extend once < ~29 days remain

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    /// Bare singleton variant -- read on nearly every invocation, so instance
    /// storage is the *right* choice here.
    Admin,
    /// Keyed, per-user variant -- one entry per depositor. This is the
    /// anti-pattern: it does NOT belong in instance storage.
    Balance(Address),
    /// Another bare singleton -- fine in instance storage.
    TotalDeposits,
}

#[contract]
pub struct SimpleVault;

#[contractimpl]
impl SimpleVault {
    pub fn initialize(env: Env, admin: Address) {
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::TotalDeposits, &0i128);
    }

    /// Deposits `amount` for `user`. Every single deposit from every single
    /// user rewrites the *entire* instance storage entry, because the
    /// balance map lives there instead of in its own persistent entries.
    pub fn deposit(env: Env, user: Address, amount: i128) {
        user.require_auth();

        let current: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::Balance(user.clone()))
            .unwrap_or(0);
        let updated = current + amount;
        env.storage().persistent().set(&DataKey::Balance(user.clone()), &updated);
        env.storage().persistent().extend_ttl(&DataKey::Balance(user.clone()), PERSISTENT_LIFETIME_THRESHOLD, PERSISTENT_BUMP_AMOUNT);

        let total: i128 = env.storage().instance().get(&DataKey::TotalDeposits).unwrap_or(0);
        env.storage().instance().set(&DataKey::TotalDeposits, &(total + amount));

        // Unbounded history log: pushed on every deposit, forever, with no
        // cap and no length check anywhere in this file.
        let mut history: Vec<i128> = env
            .storage()
            .instance()
            .get(&DataKey::TotalDeposits)
            .map(|_: i128| Vec::new(&env))
            .unwrap_or(Vec::new(&env));
        history.push_back(amount);
    }

    pub fn get_balance(env: Env, user: Address) -> i128 {
        env.storage().persistent().get(&DataKey::Balance(user)).unwrap_or(0)
    }

    pub fn has_account(env: Env, user: Address) -> bool {
        env.storage().persistent().has(&DataKey::Balance(user))
    }
}
