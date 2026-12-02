use anchor_lang::prelude::*;

#[constant]
pub const SEED: &str = "anchor";

/// Number of seconds in a UTC day. Rewards accrue in whole-day units.
pub const SECONDS_PER_DAY: i64 = 86_400;

/// Burn-to-earn bonus expressed in whole reward tokens (mint decimals are applied at runtime).
pub const BURN_REWARD_TOKENS: u64 = 1_000;
