use crate::{error::ErrorCode, SECONDS_PER_DAY};
use anchor_lang::prelude::*;
use mpl_core::{
    accounts::BaseCollectionV1,
    fetch_plugin,
    instructions::UpdateCollectionPluginV1CpiBuilder,
    types::{Attribute, Attributes, Plugin, PluginType},
};

/// Returns (staked_at, cumulative reward amount, currently claimable amount).
/// `rewards_claimed` stores already-minted base units, so claim and unstake
/// cannot pay the same elapsed days twice.
fn get_unique_attribute<'a>(attributes: &'a Attributes, key: &str) -> Result<Option<&'a str>> {
    let mut matches = attributes.attribute_list.iter().filter(|attribute| attribute.key == key);
    let attribute = matches.next();
    require!(matches.next().is_none(), ErrorCode::InvalidRewardTracking);
    Ok(attribute.map(|attribute| attribute.value.as_str()))
}

pub fn staking_rewards(
    attributes: &Attributes,
    now: i64,
    rewards_bps: u16,
    decimals: u8,
) -> Result<(i64, u64, u64)> {
    require!(
        get_unique_attribute(attributes, "staked")? == Some("true"),
        ErrorCode::AssetNotStaked
    );

    let staked_at = get_unique_attribute(attributes, "staked_at")?
        .ok_or(ErrorCode::InvalidTimestamp)?
        .parse::<i64>()
        .map_err(|_| ErrorCode::InvalidTimestamp)?;
    let elapsed = now
        .checked_sub(staked_at)
        .ok_or(ErrorCode::InvalidTimestamp)?;
    require!(elapsed >= 0, ErrorCode::InvalidTimestamp);

    let claimed = get_unique_attribute(attributes, "rewards_claimed")?
        .unwrap_or("0")
        .parse::<u64>()
        .map_err(|_| ErrorCode::InvalidRewardTracking)?;

    let whole_days = u64::try_from(elapsed / SECONDS_PER_DAY)
        .map_err(|_| ErrorCode::InvalidTimestamp)?;
    let scale = 10u64
        .checked_pow(decimals as u32)
        .ok_or(ErrorCode::InvalidRewardsBps)?;
    let total = whole_days
        .checked_mul(rewards_bps as u64)
        .and_then(|amount| amount.checked_mul(scale))
        .and_then(|amount| amount.checked_div(10_000))
        .ok_or(ErrorCode::InvalidRewardsBps)?;
    let pending = total
        .checked_sub(claimed)
        .ok_or(ErrorCode::InvalidRewardTracking)?;

    Ok((staked_at, total, pending))
}

fn change_total_staked(attributes: &mut Attributes, increment: bool) -> Result<()> {
    let mut matches = attributes
        .attribute_list
        .iter_mut()
        .filter(|attribute| attribute.key == "total_staked");
    let attribute = matches.next().ok_or(ErrorCode::InvalidStakingCount)?;
    require!(matches.next().is_none(), ErrorCode::InvalidStakingCount);

    let current = attribute
        .value
        .parse::<u64>()
        .map_err(|_| ErrorCode::InvalidStakingCount)?;
    let next = if increment {
        current.checked_add(1)
    } else {
        current.checked_sub(1)
    }
    .ok_or(ErrorCode::InvalidStakingCount)?;

    attribute.value = next.to_string();
    Ok(())
}

/// Updates the `total_staked` attribute on the MPL Core Collection.
pub fn update_total_staked<'info>(
    collection: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    mpl_core_program: &AccountInfo<'info>,
    signer_seeds: &[&[u8]],
    increment: bool,
) -> Result<()> {
    let mut attributes = fetch_plugin::<BaseCollectionV1, Attributes>(
        collection,
        PluginType::Attributes,
    )
    .map_err(|_| ErrorCode::InvalidStakingCount)?
    .1;

    change_total_staked(&mut attributes, increment)?;

    UpdateCollectionPluginV1CpiBuilder::new(mpl_core_program)
        .collection(collection)
        .payer(payer)
        .authority(Some(authority))
        .system_program(system_program)
        .plugin(Plugin::Attributes(attributes))
        .invoke_signed(&[signer_seeds])?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attributes(values: &[(&str, &str)]) -> Attributes {
        Attributes {
            attribute_list: values
                .iter()
                .map(|(key, value)| Attribute {
                    key: (*key).to_string(),
                    value: (*value).to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn claims_only_pay_newly_accrued_whole_days() {
        let mut state = attributes(&[
            ("staked", "true"),
            ("staked_at", "100"),
            ("rewards_claimed", "0"),
        ]);
        let two_and_a_half_days = 100 + 2 * SECONDS_PER_DAY + SECONDS_PER_DAY / 2;
        assert_eq!(
            staking_rewards(&state, two_and_a_half_days, 10_000, 6).unwrap(),
            (100, 2_000_000, 2_000_000)
        );

        state.attribute_list[2].value = "2000000".to_string();
        assert_eq!(staking_rewards(&state, two_and_a_half_days, 10_000, 6).unwrap().2, 0);
        assert_eq!(
            staking_rewards(&state, 100 + 3 * SECONDS_PER_DAY, 10_000, 6)
                .unwrap()
                .2,
            1_000_000
        );
    }

    #[test]
    fn malformed_or_unstaked_state_is_rejected() {
        for state in [
            attributes(&[("staked_at", "0")]),
            attributes(&[("staked", "false"), ("staked_at", "0")]),
            attributes(&[("staked", "true")]),
            attributes(&[("staked", "true"), ("staked_at", "bad")]),
            attributes(&[("staked", "true"), ("staked_at", "101")]),
            attributes(&[("staked", "true"), ("staked", "true"), ("staked_at", "0")]),
        ] {
            assert!(staking_rewards(&state, 100, 10_000, 6).is_err());
        }
    }

    #[test]
    fn collection_count_is_checked_and_other_attributes_are_preserved() {
        let mut state = attributes(&[("name", "collection"), ("total_staked", "0")]);
        assert!(change_total_staked(&mut state, false).is_err());
        change_total_staked(&mut state, true).unwrap();
        assert_eq!(state.attribute_list[1].value, "1");
        change_total_staked(&mut state, false).unwrap();
        assert_eq!(state.attribute_list[1].value, "0");
        assert_eq!(state.attribute_list[0].value, "collection");

        for invalid in [
            attributes(&[]),
            attributes(&[("total_staked", "not-a-number")]),
            attributes(&[("total_staked", "18446744073709551615")]),
            attributes(&[("total_staked", "1"), ("total_staked", "1")]),
        ] {
            let mut invalid = invalid;
            assert!(change_total_staked(&mut invalid, true).is_err());
        }
    }
}
