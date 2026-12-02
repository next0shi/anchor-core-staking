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
    #[msg("Invalid rewards bps")]
    InvalidRewardsBps,
    #[msg("Invalid staking reward tracking")]
    InvalidRewardTracking,
    #[msg("No newly accrued rewards are available to claim")]
    NoRewardsToClaim,
    #[msg("Invalid collection staking count")]
    InvalidStakingCount,
    #[msg("Collection staking statistics have already been migrated")]
    CollectionStatsAlreadyInitialized,
    #[msg("The collection transfer Oracle is invalid or uninitialized")]
    InvalidOracle,
    #[msg("The Oracle already has the correct transfer validation state")]
    OracleAlreadyUpToDate,
    #[msg("Transfers are only permitted between 09:00 and 17:00 UTC")]
    TransferOutsideWindow,
    #[msg("Oracle vault funding amount must be greater than zero")]
    InvalidOracleFunding,
}
