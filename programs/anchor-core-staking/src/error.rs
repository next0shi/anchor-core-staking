use anchor_lang::prelude::*;

#[error_code]
pub enum ErrorCode {
    #[msg("Invalid asset owner")]
    InvalidOwner,
    #[msg("Invalid update authority")]
    InvalidUpdateAuthority,
    #[msg("Asset already staked")]
    AlreadyStaked,
    #[msg("Asset not staked")]
    AssetNotStaked,
    #[msg("Invalid timestamp")]
    InvalidTimestamp,
    #[msg("Freeze period not elapsed")]
    FreezePeriodNotElapsed,
    #[msg("Invalid rewards basis points or reward calculation")]
    InvalidRewardsBps,
    #[msg("Invalid reward tracking attributes")]
    InvalidRewardTracking,
    #[msg("Invalid collection staking counter")]
    InvalidStakingCount,
    #[msg("There are no unclaimed rewards")]
    NoRewardsToClaim,
}
