//! One-time migration for collections created before `total_staked` existed.
//! The caller supplies the initial count because an on-chain program cannot
//! enumerate every asset belonging to a Core collection.

use anchor_lang::prelude::*;
use mpl_core::{
    accounts::BaseCollectionV1,
    fetch_plugin,
    instructions::{AddCollectionPluginV1CpiBuilder, UpdateCollectionPluginV1CpiBuilder},
    types::{Attribute, Attributes, Plugin, PluginAuthority, PluginType},
    ID as MPL_CORE_ID,
};

use crate::error::ErrorCode;

#[derive(Accounts)]
pub struct MigrateCollectionStats<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(
        mut,
        has_one = update_authority @ ErrorCode::InvalidUpdateAuthority,
    )]
    pub collection: Account<'info, BaseCollectionV1>,
    /// CHECK: PDA signing authority; address is checked by seeds.
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump,
    )]
    pub update_authority: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
    /// CHECK: Metaplex Core program, checked by address.
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
}

pub fn handler(
    ctx: Context<MigrateCollectionStats>,
    initial_total_staked: u64,
) -> Result<()> {
    let existing = fetch_plugin::<BaseCollectionV1, Attributes>(
        &ctx.accounts.collection.to_account_info(),
        PluginType::Attributes,
    )
    .ok()
    .map(|(_, attributes, _)| attributes);

    let had_attributes_plugin = existing.is_some();
    let mut attributes = existing.unwrap_or(Attributes {
        attribute_list: Vec::new(),
    });

    // Do not overwrite an existing count. That makes this migration safely
    // one-time and prevents a second invocation from resetting live statistics.
    insert_total_staked(&mut attributes, initial_total_staked)?;

    let collection_key = ctx.accounts.collection.key();
    let bump = [ctx.bumps.update_authority];
    let signer_seeds: &[&[u8]] = &[
        b"update_authority",
        collection_key.as_ref(),
        &bump,
    ];

    if had_attributes_plugin {
        UpdateCollectionPluginV1CpiBuilder::new(
            &ctx.accounts.mpl_core_program.to_account_info(),
        )
        .collection(&ctx.accounts.collection.to_account_info())
        .payer(&ctx.accounts.payer.to_account_info())
        .authority(Some(&ctx.accounts.update_authority.to_account_info()))
        .system_program(&ctx.accounts.system_program.to_account_info())
        .plugin(Plugin::Attributes(attributes))
        .invoke_signed(&[signer_seeds])?;
    } else {
        AddCollectionPluginV1CpiBuilder::new(
            &ctx.accounts.mpl_core_program.to_account_info(),
        )
        .collection(&ctx.accounts.collection.to_account_info())
        .payer(&ctx.accounts.payer.to_account_info())
        .authority(Some(&ctx.accounts.update_authority.to_account_info()))
        .system_program(&ctx.accounts.system_program.to_account_info())
        .plugin(Plugin::Attributes(attributes))
        .init_authority(PluginAuthority::UpdateAuthority)
        .invoke_signed(&[signer_seeds])?;
    }

    Ok(())
}


fn insert_total_staked(attributes: &mut Attributes, initial_total_staked: u64) -> Result<()> {
    require!(
        !attributes
            .attribute_list
            .iter()
            .any(|attribute| attribute.key == "total_staked"),
        ErrorCode::CollectionStatsAlreadyInitialized
    );
    attributes.attribute_list.push(Attribute {
        key: "total_staked".to_string(),
        value: initial_total_staked.to_string(),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_inserts_counter_and_preserves_existing_attributes() {
        let mut attributes = Attributes {
            attribute_list: vec![Attribute {
                key: "category".to_string(),
                value: "legacy".to_string(),
            }],
        };
        insert_total_staked(&mut attributes, 7).unwrap();
        assert_eq!(attributes.attribute_list.len(), 2);
        assert_eq!(attributes.attribute_list[0].key, "category");
        assert_eq!(attributes.attribute_list[0].value, "legacy");
        assert_eq!(attributes.attribute_list[1].key, "total_staked");
        assert_eq!(attributes.attribute_list[1].value, "7");
    }

    #[test]
    fn migration_rejects_repeated_counter_initialization() {
        let mut attributes = Attributes {
            attribute_list: vec![Attribute {
                key: "total_staked".to_string(),
                value: "12".to_string(),
            }],
        };
        assert!(insert_total_staked(&mut attributes, 0).is_err());
        assert_eq!(attributes.attribute_list[0].value, "12");
    }
}
