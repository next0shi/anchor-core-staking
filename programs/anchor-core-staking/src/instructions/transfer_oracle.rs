//! Collection-scoped Oracle adapter for UTC transfer hours.
//!
//! The collection's Oracle adapter is configured with Transfer + CanReject.
//! Transfers are allowed from 09:00:00 UTC (inclusive) until 17:00:00 UTC
//! (exclusive) when the Oracle's transfer result is `Pass`.

use anchor_lang::{prelude::*, system_program::{self, Transfer}};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    instructions::{
        AddCollectionExternalPluginAdapterV1CpiBuilder, TransferV1CpiBuilder,
    },
    types::{
        ExternalCheckResult, ExternalPluginAdapterInitInfo, ExternalValidationResult,
        HookableLifecycleEvent, OracleInitInfo, OracleValidation, PluginAuthority,
        UpdateAuthority, ValidationResultsOffset,
    },
    ID as MPL_CORE_ID,
};

use crate::error::ErrorCode;

pub const ORACLE_SEED: &[u8] = b"transfer_oracle";
pub const ORACLE_VAULT_SEED: &[u8] = b"oracle_vault";
pub const ORACLE_ACCOUNT_SPACE: usize = 8 + 5 + 1 + 1 + 32 + 8;

const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_DAY: i64 = 86_400;
const TRANSFER_OPEN_UTC: i64 = 9 * SECONDS_PER_HOUR;
const TRANSFER_CLOSE_UTC: i64 = 17 * SECONDS_PER_HOUR;
const CRANK_BOUNDARY_TOLERANCE: i64 = 5 * 60;
pub const ORACLE_CRANK_REWARD_LAMPORTS: u64 = 1_000_000; // 0.001 SOL

/// `validation` must remain the first field after Anchor's 8-byte
/// discriminator: the Core adapter uses ValidationResultsOffset::Anchor.
#[account]
pub struct TransferOracle {
    pub validation: OracleValidation,
    pub bump: u8,
    pub vault_bump: u8,
    pub collection: Pubkey,
    pub last_updated: i64,
}

#[derive(Accounts)]
pub struct InitializeTransferOracle<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(
        mut,
        has_one = update_authority @ ErrorCode::InvalidUpdateAuthority,
    )]
    pub collection: Account<'info, BaseCollectionV1>,
    /// CHECK: PDA signer for the Collection's Core external-plugin adapter.
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump,
    )]
    pub update_authority: UncheckedAccount<'info>,
    #[account(
        init,
        payer = admin,
        space = ORACLE_ACCOUNT_SPACE,
        seeds = [ORACLE_SEED, collection.key().as_ref()],
        bump,
    )]
    pub oracle: Account<'info, TransferOracle>,
    /// CHECK: Zero-data PDA owned by the System Program; stores crank SOL.
    #[account(
        init,
        payer = admin,
        space = 0,
        owner = system_program.key(),
        seeds = [ORACLE_VAULT_SEED, collection.key().as_ref()],
        bump,
    )]
    pub oracle_vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
    /// CHECK: Metaplex Core program, checked by address.
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
}

pub fn initialize_handler(ctx: Context<InitializeTransferOracle>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let transfer_result = if is_transfer_window_open(now) {
        ExternalValidationResult::Pass
    } else {
        ExternalValidationResult::Rejected
    };

    ctx.accounts.oracle.set_inner(TransferOracle {
        validation: oracle_validation(transfer_result),
        bump: ctx.bumps.oracle,
        vault_bump: ctx.bumps.oracle_vault,
        collection: ctx.accounts.collection.key(),
        last_updated: now,
    });

    let collection_key = ctx.accounts.collection.key();
    let bump = [ctx.bumps.update_authority];
    let signer_seeds: &[&[u8]] = &[
        b"update_authority",
        collection_key.as_ref(),
        &bump,
    ];

    // Bit 2 (value 4) is CanReject. Only Transfer is configured; all other
    // lifecycle events are deliberately omitted and therefore unchecked.
    AddCollectionExternalPluginAdapterV1CpiBuilder::new(
        &ctx.accounts.mpl_core_program.to_account_info(),
    )
    .collection(&ctx.accounts.collection.to_account_info())
    .payer(&ctx.accounts.admin.to_account_info())
    .authority(Some(&ctx.accounts.update_authority.to_account_info()))
    .system_program(&ctx.accounts.system_program.to_account_info())
    .init_info(ExternalPluginAdapterInitInfo::Oracle(OracleInitInfo {
        base_address: ctx.accounts.oracle.key(),
        init_plugin_authority: Some(PluginAuthority::UpdateAuthority),
        lifecycle_checks: vec![(
            HookableLifecycleEvent::Transfer,
            ExternalCheckResult { flags: 4 },
        )],
        base_address_config: None,
        results_offset: Some(ValidationResultsOffset::Anchor),
    }))
    .invoke_signed(&[signer_seeds])?;

    Ok(())
}

#[derive(Accounts)]
pub struct CrankTransferOracle<'info> {
    #[account(mut)]
    pub cranker: Signer<'info>,
    /// CHECK: Used to derive the collection-scoped Oracle and vault PDAs.
    pub collection: UncheckedAccount<'info>,
    #[account(
        mut,
        seeds = [ORACLE_SEED, collection.key().as_ref()],
        bump = oracle.bump,
        has_one = collection @ ErrorCode::InvalidOracle,
    )]
    pub oracle: Account<'info, TransferOracle>,
    #[account(
        mut,
        seeds = [ORACLE_VAULT_SEED, collection.key().as_ref()],
        bump = oracle.vault_bump,
        owner = system_program.key(),
    )]
    pub oracle_vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn crank_handler(ctx: Context<CrankTransferOracle>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let should_allow = is_transfer_window_open(now);
    let was_allowed = transfer_is_allowed(&ctx.accounts.oracle.validation)?;

    require!(
        should_allow != was_allowed,
        ErrorCode::OracleAlreadyUpToDate
    );

    let next_result = if should_allow {
        ExternalValidationResult::Pass
    } else {
        ExternalValidationResult::Rejected
    };
    ctx.accounts.oracle.validation = oracle_validation(next_result);
    ctx.accounts.oracle.last_updated = now;

    // A transition can only happen once per opening/closing boundary. Reward
    // only inside +/- 5 minutes of 09:00 or 17:00 UTC, and preserve rent.
    if is_near_transfer_boundary(now) {
        let rent_floor = Rent::get()?.minimum_balance(0);
        let spendable = ctx
            .accounts
            .oracle_vault
            .lamports()
            .saturating_sub(rent_floor);
        if spendable >= ORACLE_CRANK_REWARD_LAMPORTS {
            let collection_key = ctx.accounts.collection.key();
            let bump = [ctx.accounts.oracle.vault_bump];
            let vault_seeds: &[&[u8]] = &[
                ORACLE_VAULT_SEED,
                collection_key.as_ref(),
                &bump,
            ];
            system_program::transfer(
                CpiContext::new_with_signer(
                    ctx.accounts.system_program.to_account_info(),
                    Transfer {
                        from: ctx.accounts.oracle_vault.to_account_info(),
                        to: ctx.accounts.cranker.to_account_info(),
                    },
                    &[vault_seeds],
                ),
                ORACLE_CRANK_REWARD_LAMPORTS,
            )?;
        }
    }

    Ok(())
}

#[derive(Accounts)]
pub struct FundOracleVault<'info> {
    #[account(mut)]
    pub funder: Signer<'info>,
    /// CHECK: Used to derive the collection-scoped vault PDA.
    pub collection: UncheckedAccount<'info>,
    /// CHECK: Zero-data System Program-owned PDA holding SOL.
    #[account(
        mut,
        seeds = [ORACLE_VAULT_SEED, collection.key().as_ref()],
        bump,
        owner = system_program.key(),
    )]
    pub oracle_vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn fund_handler(ctx: Context<FundOracleVault>, amount: u64) -> Result<()> {
    require!(amount > 0, ErrorCode::InvalidOracleFunding);
    system_program::transfer(
        CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            Transfer {
                from: ctx.accounts.funder.to_account_info(),
                to: ctx.accounts.oracle_vault.to_account_info(),
            },
        ),
        amount,
    )?;
    Ok(())
}

#[derive(Accounts)]
pub struct TransferNft<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: Recipient of the Core Asset.
    pub new_owner: UncheckedAccount<'info>,
    #[account(
        mut,
        has_one = owner @ ErrorCode::InvalidOwner,
        constraint = asset.update_authority == UpdateAuthority::Collection(collection.key()) @ ErrorCode::InvalidUpdateAuthority,
    )]
    pub asset: Account<'info, BaseAssetV1>,
    pub collection: Account<'info, BaseCollectionV1>,
    /// CHECK: Included as a remaining account in the Core transfer CPI so the
    /// collection Oracle adapter can deserialize its validation result.
    #[account(
        seeds = [ORACLE_SEED, collection.key().as_ref()],
        bump = oracle.bump,
        has_one = collection @ ErrorCode::InvalidOracle,
    )]
    pub oracle: Account<'info, TransferOracle>,
    /// CHECK: Metaplex Core program, checked by address.
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn transfer_handler(ctx: Context<TransferNft>) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    require!(is_transfer_window_open(now), ErrorCode::TransferOutsideWindow);
    require!(
        transfer_is_allowed(&ctx.accounts.oracle.validation)?,
        ErrorCode::TransferOutsideWindow
    );

    let core_program = ctx.accounts.mpl_core_program.to_account_info();
    let asset = ctx.accounts.asset.to_account_info();
    let collection = ctx.accounts.collection.to_account_info();
    let owner = ctx.accounts.owner.to_account_info();
    let new_owner = ctx.accounts.new_owner.to_account_info();
    let system_program = ctx.accounts.system_program.to_account_info();
    let oracle = ctx.accounts.oracle.to_account_info();

    let mut transfer = TransferV1CpiBuilder::new(&core_program);
    transfer
        .asset(&asset)
        .collection(Some(&collection))
        .payer(&owner)
        .authority(Some(&owner))
        .new_owner(&new_owner)
        .system_program(Some(&system_program));

    // The collection's Oracle adapter points to this PDA. Core resolves the
    // external account from remaining accounts during its lifecycle check.
    transfer.add_remaining_account(&oracle, false, false);
    transfer.invoke()?;

    Ok(())
}

fn oracle_validation(transfer: ExternalValidationResult) -> OracleValidation {
    OracleValidation::V1 {
        create: ExternalValidationResult::Pass,
        transfer,
        burn: ExternalValidationResult::Pass,
        update: ExternalValidationResult::Pass,
    }
}

fn transfer_is_allowed(validation: &OracleValidation) -> Result<bool> {
    match validation {
        OracleValidation::V1 { transfer, .. } => Ok(transfer != &ExternalValidationResult::Rejected),
        OracleValidation::Uninitialized => err!(ErrorCode::InvalidOracle),
    }
}

pub fn is_transfer_window_open(unix_timestamp: i64) -> bool {
    let seconds_since_midnight = unix_timestamp.rem_euclid(SECONDS_PER_DAY);
    (TRANSFER_OPEN_UTC..TRANSFER_CLOSE_UTC).contains(&seconds_since_midnight)
}

fn is_near_transfer_boundary(unix_timestamp: i64) -> bool {
    let seconds_since_midnight = unix_timestamp.rem_euclid(SECONDS_PER_DAY);
    (seconds_since_midnight - TRANSFER_OPEN_UTC).abs() <= CRANK_BOUNDARY_TOLERANCE
        || (seconds_since_midnight - TRANSFER_CLOSE_UTC).abs() <= CRANK_BOUNDARY_TOLERANCE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_hours_are_opening_inclusive_and_closing_exclusive_utc() {
        assert!(!is_transfer_window_open(8 * SECONDS_PER_HOUR + 59 * 60 + 59));
        assert!(is_transfer_window_open(9 * SECONDS_PER_HOUR));
        assert!(is_transfer_window_open(16 * SECONDS_PER_HOUR + 59 * 60 + 59));
        assert!(!is_transfer_window_open(17 * SECONDS_PER_HOUR));
        assert!(!is_transfer_window_open(23 * SECONDS_PER_HOUR));
    }

    #[test]
    fn boundary_reward_window_is_limited_to_five_minutes() {
        assert!(is_near_transfer_boundary(9 * SECONDS_PER_HOUR));
        assert!(is_near_transfer_boundary(9 * SECONDS_PER_HOUR + 300));
        assert!(!is_near_transfer_boundary(9 * SECONDS_PER_HOUR + 301));
        assert!(is_near_transfer_boundary(17 * SECONDS_PER_HOUR + 60));
        assert!(!is_near_transfer_boundary(16 * SECONDS_PER_HOUR));
    }
}
