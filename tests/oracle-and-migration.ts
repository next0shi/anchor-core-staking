import * as anchor from "@coral-xyz/anchor";
import { Program } from "@coral-xyz/anchor";
import { expect } from "chai";
import { AnchorCoreStaking } from "../target/types/anchor_core_staking";
import { MPL_CORE_PROGRAM_ID } from "@metaplex-foundation/mpl-core";
import { SystemProgram } from "@solana/web3.js";

const SECONDS_PER_DAY = 86_400;
const SECONDS_PER_HOUR = 3_600;
const CRANK_REWARD_LAMPORTS = 1_000_000;

describe("collection transfer Oracle and collection stats migration", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);
  const program = anchor.workspace.anchorCoreStaking as Program<AnchorCoreStaking>;

  const collection = anchor.web3.Keypair.generate();
  const firstNft = anchor.web3.Keypair.generate();
  const secondNft = anchor.web3.Keypair.generate();

  const updateAuthority = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("update_authority"), collection.publicKey.toBuffer()],
    program.programId
  )[0];
  const [oracle] = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("transfer_oracle"), collection.publicKey.toBuffer()],
    program.programId
  );
  const [oracleVault] = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("oracle_vault"), collection.publicKey.toBuffer()],
    program.programId
  );

  let nonce = 0;
  const uniqueTx = () =>
    anchor.web3.ComputeBudgetProgram.setComputeUnitPrice({
      microLamports: ++nonce,
    });

  async function advanceTime(unixTimestamp: number) {
    const response = await fetch(provider.connection.rpcEndpoint, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "surfnet_timeTravel",
        params: [{ absoluteTimestamp: unixTimestamp * 1_000 }],
      }),
    });
    const result = (await response.json()) as { error?: unknown };
    if (result.error) {
      throw new Error(`surfnet_timeTravel failed: ${JSON.stringify(result.error)}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 1_000));
  }

  async function expectProgramError(action: Promise<unknown>, code: string) {
    try {
      await action;
    } catch (error) {
      expect(error).to.be.instanceOf(anchor.AnchorError);
      expect((error as anchor.AnchorError).error.errorCode.code).to.equal(code);
      return;
    }
    throw new Error(`expected Anchor error ${code}`);
  }

  async function mintAsset(asset: anchor.web3.Keypair, name: string) {
    await program.methods
      .mintAsset(name, `https://example.com/${name.toLowerCase().replace(/ /g, "-")}`)
      .accountsPartial({
        user: provider.wallet.publicKey,
        asset: asset.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([asset])
      .preInstructions([uniqueTx()])
      .rpc();
  }

  it("creates a Collection and rejects a repeated stats migration", async () => {
    await program.methods
      .createCollection("Oracle Test Collection", "https://example.com/oracle-collection")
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

    await expectProgramError(
      program.methods
        .migrateCollectionStats(new anchor.BN(0))
        .accountsPartial({
          payer: provider.wallet.publicKey,
          collection: collection.publicKey,
          updateAuthority,
          systemProgram: SystemProgram.programId,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
        })
        .preInstructions([uniqueTx()])
        .rpc(),
      "CollectionStatsAlreadyInitialized"
    );
  });

  it("installs the Transfer-only reject Oracle and cranks/rewards at 09:00 and 17:00 UTC", async () => {
    const slot = await provider.connection.getSlot("confirmed");
    const now = (await provider.connection.getBlockTime(slot)) ?? Math.floor(Date.now() / 1_000);
    const dayStart = Math.floor(now / SECONDS_PER_DAY) * SECONDS_PER_DAY;
    let targetDayStart = dayStart;
    let startAt = targetDayStart + 8 * SECONDS_PER_HOUR + 55 * 60;
    if (startAt <= now) {
      targetDayStart += SECONDS_PER_DAY;
      startAt = targetDayStart + 8 * SECONDS_PER_HOUR + 55 * 60;
    }

    // Initialize while closed so the Oracle starts as Rejected.
    await advanceTime(startAt);
    await program.methods
      .initializeTransferOracle()
      .accountsPartial({
        admin: provider.wallet.publicKey,
        collection: collection.publicKey,
        updateAuthority,
        oracle,
        oracleVault,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .preInstructions([uniqueTx()])
      .rpc();

    await program.methods
      .fundOracleVault(new anchor.BN(10_000_000))
      .accountsPartial({
        funder: provider.wallet.publicKey,
        collection: collection.publicKey,
        oracleVault,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([uniqueTx()])
      .rpc();

    await mintAsset(firstNft, "Transferable NFT");
    await mintAsset(secondNft, "Blocked NFT");

    const vaultBeforeOpenCrank = await provider.connection.getBalance(oracleVault);
    await advanceTime(startAt + 5 * 60 + 1); // 09:00:01 UTC
    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: provider.wallet.publicKey,
        collection: collection.publicKey,
        oracle,
        oracleVault,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([uniqueTx()])
      .rpc();
    expect(await provider.connection.getBalance(oracleVault)).to.equal(
      vaultBeforeOpenCrank - CRANK_REWARD_LAMPORTS
    );

    // Transfer succeeds while both the live clock and the Oracle allow it.
    const recipient = anchor.web3.Keypair.generate().publicKey;
    await program.methods
      .transferNft()
      .accountsPartial({
        owner: provider.wallet.publicKey,
        newOwner: recipient,
        asset: firstNft.publicKey,
        collection: collection.publicKey,
        oracle,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([uniqueTx()])
      .rpc();

    const vaultBeforeCloseCrank = await provider.connection.getBalance(oracleVault);
    const closeAt = targetDayStart + 17 * SECONDS_PER_HOUR;
    await advanceTime(closeAt + 1); // 17:00:01 UTC
    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: provider.wallet.publicKey,
        collection: collection.publicKey,
        oracle,
        oracleVault,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([uniqueTx()])
      .rpc();
    expect(await provider.connection.getBalance(oracleVault)).to.equal(
      vaultBeforeCloseCrank - CRANK_REWARD_LAMPORTS
    );

    await expectProgramError(
      program.methods
        .transferNft()
        .accountsPartial({
          owner: provider.wallet.publicKey,
          newOwner: recipient,
          asset: secondNft.publicKey,
          collection: collection.publicKey,
          oracle,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
        })
        .preInstructions([uniqueTx()])
        .rpc(),
      "TransferOutsideWindow"
    );

    await expectProgramError(
      program.methods
        .crankTransferOracle()
        .accountsPartial({
          cranker: provider.wallet.publicKey,
          collection: collection.publicKey,
          oracle,
          oracleVault,
          systemProgram: SystemProgram.programId,
        })
        .preInstructions([uniqueTx()])
        .rpc(),
      "OracleAlreadyUpToDate"
    );
  });
});
