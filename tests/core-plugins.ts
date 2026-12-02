import * as anchor from "@coral-xyz/anchor";
import { Program } from "@coral-xyz/anchor";
import { expect } from "chai";
import { publicKey, lamports } from "@metaplex-foundation/umi";
import {
  deserializeAssetV1,
  deserializeCollectionV1,
  Key,
  MPL_CORE_PROGRAM_ID,
} from "@metaplex-foundation/mpl-core";
import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  getAssociatedTokenAddressSync,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import { AnchorCoreStaking } from "../target/types/anchor_core_staking";
import { SystemProgram } from "@solana/web3.js";

const DAY_MS = 86_400_000;
const REWARDS_BPS = 10_000;
const FREEZE_PERIOD_DAYS = 7;

describe("NFT staking core plugins", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);
  const program = anchor.workspace.anchorCoreStaking as Program<AnchorCoreStaking>;

  const collection = anchor.web3.Keypair.generate();
  const nftForClaim = anchor.web3.Keypair.generate();
  const nftForBurn = anchor.web3.Keypair.generate();

  const updateAuthority = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("update_authority"), collection.publicKey.toBuffer()],
    program.programId
  )[0];
  const config = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("config"), collection.publicKey.toBuffer()],
    program.programId
  )[0];
  const rewardsMint = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("rewards_mint"), config.toBuffer()],
    program.programId
  )[0];
  const userRewardsAta = getAssociatedTokenAddressSync(
    rewardsMint,
    provider.wallet.publicKey
  );

  let transactionNonce = 0;
  const uniqueTx = () =>
    anchor.web3.ComputeBudgetProgram.setComputeUnitPrice({
      microLamports: ++transactionNonce,
    });

  const rewardAccounts = (asset: anchor.web3.PublicKey) => ({
    owner: provider.wallet.publicKey,
    updateAuthority,
    config,
    rewardsMint,
    userRewardsAta,
    asset,
    collection: collection.publicKey,
    mplCoreProgram: MPL_CORE_PROGRAM_ID,
    systemProgram: SystemProgram.programId,
    tokenProgram: TOKEN_PROGRAM_ID,
    associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  });

  async function rawCoreAccount(address: anchor.web3.PublicKey) {
    const account = await provider.connection.getAccountInfo(address);
    expect(account, `missing account ${address.toBase58()}`).not.to.equal(null);
    return {
      publicKey: publicKey(address.toBase58()),
      owner: publicKey(account!.owner.toBase58()),
      executable: account!.executable,
      lamports: lamports(account!.lamports),
      data: account!.data,
    };
  }

  async function assetState(address: anchor.web3.PublicKey) {
    return deserializeAssetV1(await rawCoreAccount(address));
  }

  async function collectionCount(expected: number) {
    const state = deserializeCollectionV1(
      await rawCoreAccount(collection.publicKey)
    );
    const counters = state.attributes!.attributeList.filter(
      (attribute) => attribute.key === "total_staked"
    );
    expect(counters).to.have.length(1);
    expect(counters[0].value).to.equal(expected.toString());
  }

  async function rewardBalance(): Promise<string> {
    const balance = await provider.connection.getTokenAccountBalance(userRewardsAta);
    return balance.value.amount;
  }

  async function advanceTime(params: { absoluteTimestamp: number }) {
    const response = await fetch(provider.connection.rpcEndpoint, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "surfnet_timeTravel",
        params: [params],
      }),
    });
    const result = (await response.json()) as { error?: unknown };
    if (result.error) throw new Error(`surfnet_timeTravel failed: ${JSON.stringify(result.error)}`);
    await new Promise((resolve) => setTimeout(resolve, 1_000));
  }

  async function advanceFromStake(address: anchor.web3.PublicKey, days: number) {
    const state = await assetState(address);
    const timestamp = Number(
      state.attributes!.attributeList.find((attribute) => attribute.key === "staked_at")!.value
    );
    await advanceTime({ absoluteTimestamp: timestamp * 1_000 + days * DAY_MS + 10_000 });
  }

  async function expectAnchorFailure(action: Promise<unknown>, code: string) {
    try {
      await action;
    } catch (error) {
      expect(error).to.be.instanceOf(anchor.AnchorError);
      expect((error as anchor.AnchorError).error.errorCode.code).to.equal(code);
      return;
    }
    throw new Error(`expected Anchor error ${code}`);
  }

  it("initializes collection stats and staking config", async () => {
    await program.methods
      .createCollection("Staking Test Collection", "https://example.com/collection")
      .accountsPartial({
        payer: provider.wallet.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([collection])
      .preInstructions([uniqueTx()])
      .rpc();
    await collectionCount(0);

    await program.methods
      .initialize(REWARDS_BPS, FREEZE_PERIOD_DAYS)
      .accountsPartial({
        admin: provider.wallet.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .preInstructions([uniqueTx()])
      .rpc();
  });

  it("claims rewards without unstaking or thawing the NFT", async () => {
    await program.methods
      .mintAsset("Claim Test NFT", "https://example.com/claim")
      .accountsPartial({
        user: provider.wallet.publicKey,
        asset: nftForClaim.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([nftForClaim])
      .preInstructions([uniqueTx()])
      .rpc();

    await program.methods
      .stake()
      .accountsPartial({
        owner: provider.wallet.publicKey,
        updateAuthority,
        config,
        asset: nftForClaim.publicKey,
        collection: collection.publicKey,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .preInstructions([uniqueTx()])
      .rpc();
    await collectionCount(1);

    const before = await assetState(nftForClaim.publicKey);
    const originalStakedAt = before.attributes!.attributeList.find(
      (attribute) => attribute.key === "staked_at"
    )!.value;

    await advanceFromStake(nftForClaim.publicKey, 2);
    await program.methods
      .claimRewards()
      .accountsPartial(rewardAccounts(nftForClaim.publicKey))
      .preInstructions([uniqueTx()])
      .rpc();

    expect(await rewardBalance()).to.equal("2000000");
    const after = await assetState(nftForClaim.publicKey);
    expect(after.owner).to.equal(publicKey(provider.wallet.publicKey.toBase58()));
    expect(after.freezeDelegate!.frozen).to.equal(true);
    expect(after.attributes!.attributeList.find((a) => a.key === "staked")!.value).to.equal("true");
    expect(after.attributes!.attributeList.find((a) => a.key === "staked_at")!.value).to.equal(originalStakedAt);
    expect(after.attributes!.attributeList.find((a) => a.key === "rewards_claimed")!.value).to.equal("2000000");
    await collectionCount(1);

    await expectAnchorFailure(
      program.methods
        .claimRewards()
        .accountsPartial(rewardAccounts(nftForClaim.publicKey))
        .preInstructions([uniqueTx()])
        .rpc(),
      "NoRewardsToClaim"
    );
    expect(await rewardBalance()).to.equal("2000000");
  });

  it("pays only the remaining rewards on unstake", async () => {
    await advanceFromStake(nftForClaim.publicKey, 8);
    await program.methods
      .unstake()
      .accountsPartial(rewardAccounts(nftForClaim.publicKey))
      .preInstructions([uniqueTx()])
      .rpc();

    // Eight days accrued, two were already claimed, so the final balance is 8 tokens.
    expect(await rewardBalance()).to.equal("8000000");
    await collectionCount(0);
  });

  it("burns a staked NFT using BurnDelegate and pays pending rewards plus its bonus", async () => {
    await program.methods
      .mintAsset("Burn Test NFT", "https://example.com/burn")
      .accountsPartial({
        user: provider.wallet.publicKey,
        asset: nftForBurn.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([nftForBurn])
      .preInstructions([uniqueTx()])
      .rpc();

    await program.methods
      .stake()
      .accountsPartial({
        owner: provider.wallet.publicKey,
        updateAuthority,
        config,
        asset: nftForBurn.publicKey,
        collection: collection.publicKey,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .preInstructions([uniqueTx()])
      .rpc();
    await collectionCount(1);

    await advanceFromStake(nftForBurn.publicKey, 3);
    await program.methods
      .burnStakedNft()
      .accountsPartial(rewardAccounts(nftForBurn.publicKey))
      .preInstructions([uniqueTx()])
      .rpc();

    // Prior 8 tokens + 3 pending tokens + 1,000-token burn bonus.
    expect(await rewardBalance()).to.equal("1011000000");
    const burned = await provider.connection.getAccountInfo(nftForBurn.publicKey);
    if (burned !== null) {
      expect(burned.data.length).to.equal(1);
      expect(burned.data[0]).to.equal(Key.Uninitialized);
    }
    await collectionCount(0);

    try {
      await program.methods
        .burnStakedNft()
        .accountsPartial(rewardAccounts(nftForBurn.publicKey))
        .preInstructions([uniqueTx()])
        .rpc();
      throw new Error("burning the same NFT twice should fail");
    } catch (error) {
      expect((error as Error).message).not.to.equal("burning the same NFT twice should fail");
    }
    expect(await rewardBalance()).to.equal("1011000000");
  });
});
