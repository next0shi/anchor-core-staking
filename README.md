# Anchor Core Staking

An NFT staking program for [Metaplex Core](https://developers.metaplex.com/core) assets, built with Anchor. Holders stake NFTs from a collection, the NFTs are frozen while staked, and staking earns SPL reward tokens per whole day. Rewards can be claimed without unstaking, and a staked NFT can be burned for a bonus.

All staking state lives **on the Core accounts themselves** (as `Attributes` plugin entries) rather than in separate program PDAs.

## Features

- **Stake / Unstake**: freeze an NFT with a `FreezeDelegate` and record staking state in its `Attributes`. Unstaking enforces a minimum freeze period.
- **Claim rewards**: mint accrued rewards while the NFT stays staked and frozen. Safe to call repeatedly; it never pays the same days twice.
- **Burn-to-earn**: burn a staked NFT and receive pending rewards plus a flat bonus of 1,000 reward tokens.
- **On-chain collection stats**: a `total_staked` counter is stored in the Collection's `Attributes` plugin and kept in sync by stake, unstake and burn.
- **Whole-day accrual**: partial days earn nothing.

## Instructions

| Instruction                                      | Signer                     | Description                                                                                                                  |
| ------------------------------------------------ | -------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `initialize(rewards_bps, freeze_period)`         | admin                      | Creates the staking `Config` and the rewards mint for a collection.                                                          |
| `create_collection(name, uri)`                   | payer + collection keypair | Creates the Core Collection with the update-authority PDA as authority and a `total_staked = "0"` attribute.                 |
| `mint_asset(name, uri)`                          | user + asset keypair       | Mints an NFT into the collection.                                                                                            |
| `stake`                                          | owner                      | Freezes the NFT, writes staking attributes, increments `total_staked`.                                                       |
| `unstake`                                        | owner                      | Pays remaining rewards, thaws and removes the freeze, resets attributes, decrements `total_staked`.                          |
| `claim_rewards`                                  | owner                      | Mints newly accrued rewards. The NFT stays staked and frozen.                                                                |
| `burn_staked_nft`                                | owner                      | Burns the staked NFT, decrements `total_staked`, pays pending rewards plus the burn bonus.                                   |
| `initialize_transfer_oracle`                     | admin                      | Optional. Adds the transfer-hours Oracle adapter to the Collection (see [Optional Oracle](#optional-oracle-transfer-hours)). |
| `fund_oracle_vault(amount)`                      | funder                     | Optional. Deposits SOL into the Oracle reward vault.                                                                         |
| `crank_transfer_oracle`                          | anyone                     | Optional. Updates the Oracle state at the 09:00 / 17:00 UTC boundaries and pays the cranker.                                 |
| `transfer_nft`                                   | owner                      | Optional. Transfers an NFT, checking the live Clock and passing the Oracle to the Core transfer CPI.                         |
| `migrate_collection_stats(initial_total_staked)` | admin                      | One-time migration for Collections that predate `total_staked`.                                                              |

## Accounts and PDAs

| PDA                | Seeds                              | Purpose                                                                               |
| ------------------ | ---------------------------------- | ------------------------------------------------------------------------------------- |
| `update_authority` | `["update_authority", collection]` | Collection update authority. Signs all authority-managed plugin changes and the burn. |
| `config`           | `["config", collection]`           | Stores `rewards_bps`, `freeze_period`, bumps. Mint authority of the rewards mint.     |
| `rewards_mint`     | `["rewards_mint", config]`         | SPL reward token mint.                                                                |

## On-chain state

### Asset `Attributes`

| Key               | Value                      | Meaning                                                                                                    |
| ----------------- | -------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `staked`          | `"true"` / `"false"`       | Whether the asset is currently staked.                                                                     |
| `staked_at`       | unix timestamp (seconds)   | When staking began. `"0"` after unstake.                                                                   |
| `rewards_claimed` | base units (u64 as string) | **Cumulative** amount already minted for the current stake. Removed on unstake, so a restake starts fresh. |

Unrelated attributes on the asset are preserved across stake and unstake.

### Collection `Attributes`

| Key            | Value                                              |
| -------------- | -------------------------------------------------- |
| `total_staked` | Number of currently staked assets (u64 as string). |

The plugin is created at collection creation with `PluginAuthority::UpdateAuthority`, so only the program's PDA can change it.

## Reward math

```
whole_days = (now - staked_at) / 86_400
total      = whole_days * rewards_bps * 10^decimals / 10_000
pending    = total - rewards_claimed
```

- `rewards_bps = 10_000` pays 1 whole token per day.
- `claim_rewards` stores the new **cumulative** `total` in `rewards_claimed` (not just the amount of this claim). This is what makes repeated claims idempotent and lets `unstake` and `burn_staked_nft` pay only the remainder.
- All arithmetic is checked. Overflow or underflow returns an error.

Example (`rewards_bps = 10_000`, 6 decimals): 2.5 days after staking, `total = 2_000_000`. After claiming, `rewards_claimed = 2_000_000` and a second claim fails with `NoRewardsToClaim` until day 3.

## Instruction flows

### Stake

1. Fetch existing asset `Attributes` (if any). Reject if `staked` is already `"true"` or appears more than once.
2. Write `staked = true`, `staked_at = now`, `rewards_claimed = 0` (add or update the plugin, signed by the PDA).
3. Add `FreezeDelegate { frozen: true }` (owner-managed, owner signs).
4. Increment the collection's `total_staked`.

### Claim rewards

1. Compute `pending` from the asset's attributes. Fail with `NoRewardsToClaim` if it is zero.
2. Set `rewards_claimed` to the cumulative total (PDA signs).
3. Mint `pending` tokens to the owner's ATA (created if needed).
4. Does **not** touch the freeze, `staked`, or `staked_at`.

### Unstake

1. Compute `pending` and elapsed time. Require `elapsed_days >= freeze_period`, otherwise `FreezePeriodNotElapsed`.
2. Reset attributes: `staked = false`, `staked_at = 0`, drop `rewards_claimed`.
3. Thaw (`frozen: false`, PDA signs), then remove the `FreezeDelegate` plugin (owner signs).
4. Decrement `total_staked`.
5. Mint `pending` tokens.

### Burn staked NFT

1. Compute `pending` rewards.
2. Thaw the asset (PDA signs).
3. Owner adds a `BurnDelegate` plugin whose authority is the `update_authority` PDA.
4. PDA signs `BurnV1` on the owner's behalf.
5. Decrement `total_staked` in the same transaction.
6. Mint `pending + BURN_REWARD_TOKENS * 10^decimals` tokens.

Note: burning does not enforce the freeze period. Only `unstake` does.

## Constants

| Constant             | Value      | Description                                               |
| -------------------- | ---------- | --------------------------------------------------------- |
| `SEED`               | `"anchor"` | Base seed constant.                                       |
| `SECONDS_PER_DAY`    | `86_400`   | Reward accrual unit.                                      |
| `BURN_REWARD_TOKENS` | `1_000`    | Burn bonus in whole tokens (decimals applied at runtime). |

## Errors

| Error                    | Meaning                                                                                   |
| ------------------------ | ----------------------------------------------------------------------------------------- |
| `InvalidUpdateAuthority` | Asset or collection authority does not match.                                             |
| `InvalidOwner`           | Signer does not own the asset.                                                            |
| `AlreadyStaked`          | Asset is already staked.                                                                  |
| `AssetNotStaked`         | Asset has no staking attributes or `staked != "true"`.                                    |
| `InvalidTimestamp`       | `staked_at` is missing, malformed, or in the future.                                      |
| `FreezePeriodNotElapsed` | Unstake attempted before `freeze_period` whole days.                                      |
| `InvalidRewardsBps`      | Reward calculation overflow or invalid basis points.                                      |
| `InvalidRewardTracking`  | Duplicate or malformed `staked` / `rewards_claimed` attributes, or claimed exceeds total. |
| `InvalidStakingCount`    | Collection `total_staked` is missing, duplicated, malformed, or would over/underflow.     |
| `NoRewardsToClaim`       | Nothing new has accrued since the last claim.                                             |

## Design notes

- **Defensive attribute parsing.** `get_unique_attribute` rejects duplicate keys, so a malformed attribute list cannot be used to double-count rewards.
- **Shared logic in `instructions/staking.rs`.** `staking_rewards` (reward math) and `update_total_staked` (collection counter) are used by claim, unstake and burn, so the three paths cannot drift apart.
- **Authority split.** The Attributes plugins are authority-managed (PDA signs). The `FreezeDelegate` and `BurnDelegate` are owner-managed, so the owner signs their add and remove CPIs.
- **Atomic updates.** The collection counter, asset attributes, and token mint all happen in one transaction.

## Project layout

```
programs/anchor-core-staking/src/
├── constants.rs
├── error.rs
├── lib.rs
└── instructions/
    ├── mod.rs
    ├── initialize.rs
    ├── create_collection.rs
    ├── mint_asset.rs
    ├── stake.rs
    ├── unstake.rs
    ├── claim_rewards.rs
    ├── burn_staked_nft.rs
    ├── transfer_oracle.rs  # optional transfer-hours Oracle and crank
    └── staking.rs          # shared reward math and collection counter helpers
tests/
└── core-plugins.ts
```

## Testing

### Rust unit tests

`staking.rs` includes unit tests for the reward math and counter logic:

```bash
cargo test -p anchor-core-staking
```

They cover whole-day accrual, claim idempotency, rejection of malformed or unstaked state, and counter bounds.

### Integration tests

`tests/core-plugins.ts` runs the full flow end to end (Mocha + Chai) with `rewards_bps = 10_000` and `freeze_period = 7` days. It advances the clock with the `surfnet_timeTravel` RPC method, so it needs a validator that supports it (Surfpool).

```bash
anchor test
```

## Optional Oracle: transfer hours

The Collection receives a Metaplex Core Oracle external-plugin adapter configured for the `Transfer` lifecycle only, with `CanReject` capability. The Oracle account is a collection-scoped PDA:

- Oracle PDA seeds: `[b"transfer_oracle", collection_pubkey]`
- SOL reward vault PDA seeds: `[b"oracle_vault", collection_pubkey]`

The Oracle stores a serialized `OracleValidation` immediately after its Anchor discriminator. The adapter uses `ValidationResultsOffset::Anchor`, so do not add fields before `validation` or change the account serialization layout without also changing the adapter offset.

The transfer window is 09:00:00 UTC inclusive to 17:00:00 UTC exclusive. During the window, the Oracle returns `Pass`; outside it, it returns `Rejected`. `create`, `update`, and `burn` return `Pass`. `Approved` is not used because the adapter is configured as reject-only; this is deliberate.

### Oracle setup and crank

After creating a Collection, initialize the Oracle once:

```ts
await program.methods
  .initializeTransferOracle()
  .accounts({
    admin,
    collection,
    updateAuthority,
    oracle,
    oracleVault,
    systemProgram: SystemProgram.programId,
    mplCoreProgram: MPL_CORE_PROGRAM_ID,
  })
  .rpc();
```

Derive the PDAs in the client using the seeds above. Fund the reward vault (the amount below is 0.01 SOL):

```ts
await program.methods
  .fundOracleVault(new anchor.BN(10_000_000))
  .accounts({
    funder,
    collection,
    oracleVault,
    systemProgram: SystemProgram.programId,
  })
  .rpc();
```

A permissionless keeper/cranker calls `crankTransferOracle` at the opening and closing boundaries. The program pays 0.001 SOL from the vault to the cranker when the state changes within five minutes of 09:00 or 17:00 UTC. No reward is paid if the vault has insufficient spendable lamports. The reward and tolerance are constants in `transfer_oracle.rs` and can be adjusted.

There is no autonomous scheduler on Solana: run a keeper/cron job to call the crank. If the close crank is missed, the on-chain Oracle can remain stale until a later crank. The program's `transferNft` instruction independently checks the live Clock as well as the Oracle, but callers should route transfers through this instruction (or pass the Oracle PDA as a remaining account in their own Core `TransferV1` CPI). Keep the keeper running; an Oracle is not a substitute for reliable crank operations.

The `transferNft` instruction passes the Oracle PDA as a read-only remaining account to the Metaplex Core transfer CPI, as required by the Collection's Oracle adapter.

## Existing Collections: one-time stats migration

Collections created before this change do not have the `total_staked` Attribute. Call `migrateCollectionStats(initialTotalStaked)` once for each such Collection. The instruction:

- reads and preserves any existing Collection Attributes;
- adds `total_staked` with the supplied initial count;
- leaves the freeze rules unchanged: the freeze period is enforced for unstaking, and burn-to-earn remains an irreversible exit path that is not blocked by the freeze period.
