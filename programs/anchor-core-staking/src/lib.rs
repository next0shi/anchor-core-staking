#![allow(unexpected_cfgs, deprecated, ambiguous_glob_reexports)]

pub mod constants;
pub mod error;
pub mod instructions;
pub mod state;

use anchor_lang::prelude::*;

pub use constants::*;
pub use instructions::*;
pub use state::*;

declare_id!("FkP21JjeMc9gcq9iBQBHfLocaLsxCYGLg4jgwin6pBwG");

#[program]
pub mod anchor_core_staking {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, rewards_bps: u16, freeze_period: u16) -> Result<()> {
        initialize::handler(ctx, rewards_bps, freeze_period)
    }

    pub fn create_collection(ctx: Context<CreateCollection>, name: String, uri: String) -> Result<()> {
        create_collection::handler(ctx, name, uri)
    }

    pub fn mint_asset(ctx: Context<MintAsset>, name: String, uri: String) -> Result<()> {
        mint_asset::handler(ctx, name, uri)
    }

    pub fn stake(ctx: Context<Stake>) -> Result<()> {
        stake::handler(ctx)
    }

    pub fn unstake(ctx: Context<Unstake>) -> Result<()> {
        unstake::handler(ctx)
    }

    pub fn claim_rewards(ctx: Context<ClaimRewards>) -> Result<()> {
        claim_rewards::handler(ctx)
    }

    pub fn burn_staked_nft(ctx: Context<BurnStakedNft>) -> Result<()> {
        burn_staked_nft::handler(ctx)
    }

    /// One-time migration for collections created before total_staked existed.
    pub fn migrate_collection_stats(
        ctx: Context<MigrateCollectionStats>,
        initial_total_staked: u64,
    ) -> Result<()> {
        migrate_collection_stats::handler(ctx, initial_total_staked)
    }

    /// Initializes the collection-scoped Oracle and installs its Transfer-only adapter.
    pub fn initialize_transfer_oracle(ctx: Context<InitializeTransferOracle>) -> Result<()> {
        transfer_oracle::initialize_handler(ctx)
    }

    /// Permissionlessly synchronize the Oracle around the 09:00/17:00 UTC boundaries.
    pub fn crank_transfer_oracle(ctx: Context<CrankTransferOracle>) -> Result<()> {
        transfer_oracle::crank_handler(ctx)
    }

    /// Refill the Oracle's SOL reward vault.
    pub fn fund_oracle_vault(ctx: Context<FundOracleVault>, amount: u64) -> Result<()> {
        transfer_oracle::fund_handler(ctx, amount)
    }

    /// Transfer a Core NFT through this program, passing the Oracle as a Core CPI remaining account.
    pub fn transfer_nft(ctx: Context<TransferNft>) -> Result<()> {
        transfer_oracle::transfer_handler(ctx)
    }
}
