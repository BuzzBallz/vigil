# Deploying the Vigil program to mainnet-beta

This runbook is for the person who signs. Follow it in order; every command is in its own block.
Nothing here was run against mainnet while it was written: no deploy, no signature.

**Since then [E].** Section 5 ran: the program was deployed on 4 Dec 2026 at 13:50 UTC, slot
477,396,866, with the 713,016-byte binary of section 1, and the binary on chain equals the local
build byte for byte (`docs/receipts/deploy-4fAngP3KaAZ1zh8q.json`). The deploy was resumed with
`--buffer` over 3 and 4 Dec, as that receipt records. The program has not been upgraded, extended
or closed since (sections 7 and 8 have not run). The figures of record are in
`docs/launch-facts.md`, section 2.

Labels: **[E]** executed while this was written (2026-12-02), **[R]** read on a primary source
(cited), **[I]** inferred, **[D]** decision.

**Commands that move real funds** are marked **MOVES REAL FUNDS** above their block. There are
four: the deploy (section 5), an upgrade and an extension (section 7), and a close (section 8).
Everything else reads the chain, builds locally or prints.

---

## 1. What the deploy costs and what it locks

The program binary is `target/deploy/vigil.so`, **713,016 bytes** at opt-level "z" [E, the build of
2026-12-03, commit `95c39e0`]. Every figure of this section is for that size: if the program changes
again, recompute them (section 4 reads the live rent) before asking for a go-ahead.

### Accounts a first deploy creates [R]

| Account            | Data size                    | Source                                                               |
| ------------------ | ---------------------------- | -------------------------------------------------------------------- |
| Buffer (temporary) | program + 37 bytes = 713,053 | `size_of_buffer_metadata()` = 37, `loader-v3-interface/src/state.rs` |
| ProgramData        | program + 45 bytes = 713,061 | `size_of_programdata_metadata()` = 45, same file                     |
| Program            | 36 bytes                     | `size_of_program()` = 36, same file                                  |

ProgramData is sized to the program exactly: with no `--max-len`, `process_program_deploy` in
`cli/src/program.rs` takes the program length (Agave v4.4.2), and the CLI's help says the default
is "the length of the original deployed program" [E: `solana program deploy --help` of the installed
`solana-cli 4.4.2`].

### Is the buffer's rent needed on top of the ProgramData's? No [R]

- `do_process_program_deploy` (`cli/src/program.rs`, v4.4.2) creates the buffer with
  `create_buffer(..., min_rent_exempt_program_data_balance, program_len)`: the buffer is funded with
  the **ProgramData's** rent (8 bytes of rent more than a buffer needs), then written chunk by chunk.
- The final transaction creates the Program account (paid by the payer), then calls
  `DeployWithMaxDataLen`. In the loader (`programs/bpf_loader/src/lib.rs`, v4.4.2), that branch first
  moves the buffer's lamports to the payer, then creates ProgramData with the rent from the payer:
  the buffer's rent is recycled into the ProgramData's.
- So the payer never holds both at once. The peak it needs is ProgramData rent + Program rent + fees.
- The CLI's own balance check (`check_payer`, same file) asks for the ProgramData rent plus the fees
  of every message, **not** the Program account's rent: a wallet that passes the check can still
  fail at the last transaction, leaving a funded buffer (section 9).

These were read through a fetching tool that summarises long files; the function names and the
logic are what it reported. Re-read `process_program_deploy`, `do_process_program_deploy`,
`check_payer` and the `DeployWithMaxDataLen` branch on GitHub at tag v4.4.2 if the figure matters to
the lamport.

### Rent: two rates

Our first estimates (2 Dec) gave rent as `(bytes + 128) × 6,960` lamports, written for this program
as `(bytes + 173) × 6,960` (45 bytes of ProgramData metadata included). **Mainnet answers a lower
rate** [E: read-only `getMinimumBalanceForRentExemption` on
`https://api.mainnet-beta.solana.com`, 2026-12-02 and again 2026-12-03]: 650,240 lamports for 0
bytes, 27,879,040 for 5,360 bytes (the trader account of `scripts/g0-mainnet/RUNBOOK.md`), 3,623,000,120 for 713,061
bytes, 833,120 for 36 bytes, i.e. `(bytes + 128) × 5,080`. Both are shown; re-read the live figure just before deploying (section 4).

| Item                                                                                    | At 6,960 lamports per byte (first estimate) | At 5,080 (mainnet, 2026-12-03)  |
| --------------------------------------------------------------------------------------- | ------------------------------------------- | ------------------------------- |
| ProgramData rent, 713,061 bytes (locked while deployed)                                 | 4,963,795,440 (4.963795440 SOL)             | 3,623,000,120 (3.623000120 SOL) |
| Program account rent, 36 bytes (never recoverable, see section 8)                       | 1,141,440                                   | 833,120                         |
| Buffer rent, 713,053 bytes (temporary, recycled)                                        | 4,963,739,760                               | 3,622,959,480                   |
| Fees, 709 signatures at 5,000 lamports each [I]                                         | 3,545,000                                   | 3,545,000                       |
| A system account must stay rent-exempt after a transaction: keep the 0-byte minimum [I] | 890,880                                     | 650,240                         |
| **Must be in the wallet when the deploy starts**                                        | **4,969,372,760 (4.97 SOL)**                | **3,628,028,480 (3.63 SOL)**    |
| Spent for good after the deploy                                                         | 1,141,440 + 3,545,000                       | 833,120 + 3,545,000             |
| Locked while deployed, recoverable by closing ProgramData                               | 4,963,795,440                               | 3,623,000,120                   |

The fee line is inferred: a write transaction carries at most 1,012 bytes of program when the
authority is the payer (1,232-byte packet less the message's own 219 bytes and one byte of
length; the CLI's `calculate_max_chunk_size`), so 705 writes, plus the buffer's creation and the
final deploy with two signatures each. The CLI adds **no priority fee** unless
`--with-compute-unit-price` is given (`cli/src/compute_budget.rs`, v4.4.2) [R]. With a priority fee,
or a separate upgrade-authority signer, the count and the fee rise.

After the deploy, the guarded launch needs a little more SOL for the program's own accounts and
the Phoenix registrations: `cargo run -p vigil-cli -- plan bootstrap` and `plan onboard` print it
(at 5,080 lamports per byte: 0.0137 SOL of rent for the bootstrap, 0.0622 SOL for the onboarding
of which 0.0558 SOL are the two Phoenix trader accounts registered on 2 Dec (`scripts/g0-mainnet`), 0.0015 SOL for the hedge's
PhUSD account, plus 5,000 lamports per transaction). With the trader accounts already registered,
the launch at its minimal amounts (2026-12-03) needs, beyond the deploy, **0.03 SOL, 28 USDC and
about $25 of TSLAx** in the wallet (`GUARDED-LAUNCH.md` section 1); of that, 0.020645120 SOL of rent
and about 0.00012 SOL of fees are spent for good.

**No deploy without the owner's go-ahead on the figure** (decision of 2 Dec).

---

## 2. Before you start

Open a terminal at the repository root and set the path (the desktop tools do not load your shell
profile):

```bash
export PATH="$HOME/.local/share/solana/install/active_release/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
```

You need two keypair files, both outside every repository, created as in
`scripts/g0-mainnet/RUNBOOK.md` sections 3 and 4:

- the **wallet** (`$HOME/.config/solana/vigil/g0-wallet-keypair.json` in that runbook): it pays,
  it becomes the **upgrade authority**, and therefore the only key that can run `init-pool` (the
  program reserves `init_pool` to its upgrade authority) and later upgrade or close the program;
- the **program keypair** (`$HOME/.config/solana/vigil/vigil-program-keypair.json`): its public key is
  the program id and must equal `declare_id!` in `programs/vigil/src/lib.rs`. The Phoenix trader
  accounts registered on 2 Dec (`scripts/g0-mainnet`) are tied to that id.

Nothing else reads these files. The commands below take their paths; only you run them.

Check the program id:

```bash
solana-keygen pubkey "$HOME/.config/solana/vigil/vigil-program-keypair.json"
```

It must print the address in `declare_id!` (today `BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY`).
If it does not, stop: a program deployed at another id is useless to the registered accounts, and
the operator tool refuses any id other than `declare_id!`.

---

## 3. Build the binary and record its hash

```bash
cargo build-sbf --manifest-path programs/vigil/Cargo.toml
```

```bash
ls -l target/deploy/vigil.so
```

Expected: 713,016 bytes for the tree of 2026-12-03 (commit `95c39e0`). Any other size means another tree: find out why
before going further.

```bash
cargo test --workspace
```

Every test must pass; they run against this exact `.so` and refuse a stale one.

```bash
shasum -a 256 target/deploy/vigil.so
```

Write the hash down: the dump of section 6 must give the same. On 2026-12-03 it was
`82aa7a9d89fbebbd573eaacbfb80e07ab8fa42729a1c3f65b6badc4f9de98e13` [E]; the value of your build is
the one that counts.

```bash
cargo run -p vigil-cli -- program-hash target/deploy/vigil.so
```

This is the SHA-256 of the binary with its trailing zero bytes removed, the hash the operator tool
compares with the chain before every command (ProgramData holds the ELF followed by zero padding up
to its allocated length, and an ELF may itself end in zeros, so both sides are trimmed the same
way). Put it in `VIGIL_PROGRAM_SHA256` of `tools/vigil-cli/.env`. On 2026-12-03:
`fb46a57ed02a9c94be8622469533bd9d87e7b71649ece4b2fd289f12bfb78ae3` [E].

---

## 4. Read the live rent and the wallet's balance

```bash
solana rent 713061 --url https://api.mainnet-beta.solana.com
```

```bash
solana rent 36 --url https://api.mainnet-beta.solana.com
```

Add the two, plus 0.0035 SOL of fees and 0.0007 SOL of margin: that is what the wallet must hold
(section 1's last column on 2026-12-03).

```bash
solana balance "$(solana-keygen pubkey "$HOME/.config/solana/vigil/g0-wallet-keypair.json")" --url https://api.mainnet-beta.solana.com
```

---

## 5. Deploy

**MOVES REAL FUNDS**: about 3.63 SOL at the 2026-12-03 rate (4.97 SOL at the first estimate's), of which the
ProgramData rent stays locked in the program until it is closed.

```bash
solana program deploy target/deploy/vigil.so --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json" --program-id "$HOME/.config/solana/vigil/vigil-program-keypair.json" --upgrade-authority "$HOME/.config/solana/vigil/g0-wallet-keypair.json"
```

- `--keypair` is the fee payer; `--upgrade-authority` the same wallet; `--program-id` the program
  keypair (a signer is required for a first deploy).
- No `--final`: a program without an upgrade authority can never create a pool.
- No `--max-len`: ProgramData is sized to the binary; a larger binary later is handled in section 7.
- Before the writes, the CLI prints a 12-word **seed phrase of the intermediate buffer**. Copy it
  somewhere safe until the deploy ends: it is what resumes a failed deploy or recovers the buffer's
  lamports (section 9).
- It sends about 707 transactions and takes a few minutes. Do not interrupt it.

The CLI prints `Program Id: <the declare_id! address>` and a signature at the end.

### What happened on 3 and 4 Dec 2026, and how to land the writes [E]

The program was deployed on 4 Dec 2026 at 13:50:32 UTC, slot 477,396,866 (receipt
`docs/receipts/deploy-4fAngP3KaAZ1zh8q.json`: the on-chain bytes equal the local binary). The
command above created the buffer and then landed almost nothing through the public endpoint:

| Attempt                                                            | Write transactions landed                                    |
| ------------------------------------------------------------------ | ------------------------------------------------------------ |
| the command as written (the CLI's default sender, no priority fee) | 0 of 705, the five sign attempts used up                     |
| resumed with `--buffer`, `--use-rpc`, `--with-compute-unit-price`  | 5.5% of the binary in half an hour: the endpoint answers 429 |
| the same, through `scripts/mainnet/paced-relay.py` on 127.0.0.1    | the remaining 94.5% in 14 minutes, then the deploy itself    |

`--use-rpc` is meant for a stake-weighted endpoint [R, solana.com/docs/programs/deploying]; the
public one allows about four `sendTransaction` a second per IP, and the CLI sends several hundred at
once. Either use such an endpoint, or pace the public one with the relay:

```bash
python3 scripts/mainnet/paced-relay.py
```

and, in another terminal, the deploy with `--url http://127.0.0.1:8899 --use-rpc
--with-compute-unit-price 10000 --max-sign-attempts 50` (and `--buffer <keypair>` to resume). The
relay never sees a key: it forwards transactions the CLI has signed, three a second, skips the ones
it has just forwarded and drops the ones whose blockhash is about to expire, which the CLI re-signs.
Its tests: `python3 -m unittest scripts/mainnet/test_paced_relay.py`.

Resuming needs the buffer's keypair, rebuilt from the 12 words the first run prints:
`solana-keygen recover -o <file>`, **pressing Enter at the passphrase prompt**. A passphrase typed
there gives another address; the address shown must be the buffer's before answering `y`. A failed
or interrupted deploy loses nothing: the rent sits in the buffer, which only the wallet can write
or close, and the chunks already written are skipped. In all, the two days of attempts cost
3,755,089 lamports of fees (0.0038 SOL).

---

## 6. Check the result

```bash
solana program show BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY --url https://api.mainnet-beta.solana.com
```

Expected: `Authority` = the wallet; `Data Length: 713016`; `Balance` = the ProgramData rent of
section 4.

```bash
solana program dump BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY /tmp/vigil-onchain.so --url https://api.mainnet-beta.solana.com
```

```bash
shasum -a 256 /tmp/vigil-onchain.so
```

Must equal the hash of section 3. `dump` writes the ProgramData bytes after its 45-byte metadata,
padding included [R: `process_dump`, v4.4.2]; a first deploy with the default `--max-len` has no
padding, so the two files are identical. After an upgrade with a smaller binary they are not: use
the next command then.

```bash
cargo run -p vigil-cli -- program-check
```

Reads the program and its ProgramData, checks the cluster's genesis hash and compares the trimmed
hash with `VIGIL_PROGRAM_SHA256`; prints the upgrade authority and the ProgramData's lamports. Every
state-changing command of the tool makes the same check before it simulates. Then go on with
`scripts/mainnet/GUARDED-LAUNCH.md`.

---

## 7. Upgrading later

Build and verify the new binary as in section 3 (new hash in `VIGIL_PROGRAM_SHA256` only after the
upgrade has landed: until then the tool must refuse to talk to the old binary with the new hash).

**MOVES REAL FUNDS**: a new buffer is funded and written (its rent comes back at the end), plus the
fees of about 690 transactions; if the new binary is larger, the ProgramData is extended and the
added bytes' rent is paid.

```bash
solana program deploy target/deploy/vigil.so --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json" --program-id BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY --upgrade-authority "$HOME/.config/solana/vigil/g0-wallet-keypair.json"
```

For an upgrade `--program-id` may be the address. The CLI extends ProgramData automatically when
the binary grows (`--no-auto-extend` turns that off) [E: `--help`]. To extend explicitly first:

**MOVES REAL FUNDS**: the rent of the added bytes (at 5,080 lamports per byte on 2026-12-02).

```bash
solana program extend BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY <ADDITIONAL_BYTES> --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json"
```

The loader charges only the shortfall between the rent of the new length and what ProgramData
already holds (`common_extend_program`, v4.4.2) [R]; recent versions may refuse extensions below a
minimum size [R, not confirmed for mainnet's feature set]. Then run section 6 again, with the new
hash.

---

## 8. Closing the program and recovering its rent

**Read this first.** Closing is irreversible: a closed program id can never be deployed again, and
the CLI refuses without `--bypass-warning` [R: `CLOSE_PROGRAM_WARNING`, `cli/src/program.rs`].
Every Vigil account (pool, USDC vault, escrows, margin accounts) is owned by the program; once it is
closed, **nothing can move the USDC or the tokens they still hold**. Run the wind-down of
`GUARDED-LAUNCH.md` first and check with `vigil status` that the vault, the escrows and both Phoenix
accounts are empty.

What comes back: the ProgramData's lamports, to the recipient. What does not: the Program account's
36-byte rent (the close leaves it in place [R]), the rent of every Vigil account (the program has no
instruction that closes its pool, vault, transit, calendar, assets, margin accounts, PhUSD
accounts, escrows or lender positions; only the allowlist entries close, by `revoke`), and the two
Phoenix trader accounts (no public close instruction, `scripts/g0-mainnet/RUNBOOK.md`).

**MOVES REAL FUNDS** (to you) and **IRREVERSIBLE**.

```bash
solana program close BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY --bypass-warning --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json" --authority "$HOME/.config/solana/vigil/g0-wallet-keypair.json" --recipient "$(solana-keygen pubkey "$HOME/.config/solana/vigil/g0-wallet-keypair.json")"
```

Leftover buffers of failed deploys (each holds a ProgramData-sized rent):

```bash
solana program show --buffers --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json"
```

**MOVES REAL FUNDS** (to you): closes every buffer whose authority is the wallet.

```bash
solana program close --buffers --url https://api.mainnet-beta.solana.com --keypair "$HOME/.config/solana/vigil/g0-wallet-keypair.json"
```

---

## 9. When something fails

| What you see                                                       | What it means                                                                                                         | What to do                                                                                                                                                                                         |
| ------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `solana-keygen pubkey` of the program keypair is not `declare_id!` | wrong file                                                                                                            | stop; never deploy at another id                                                                                                                                                                   |
| the CLI refuses before any transaction for lack of funds           | `check_payer`: the wallet holds less than ProgramData rent + fees                                                     | fund the wallet (section 4); nothing was spent                                                                                                                                                     |
| `Account allocation failed`                                        | the buffer could not be created                                                                                       | usually funds or a network error; nothing written yet; check `program show --buffers`                                                                                                              |
| `Data writes to account failed` / `N write transactions failed`    | some writes did not land                                                                                              | resume: recover the buffer keypair with the printed seed phrase (`solana-keygen recover -o <path>`), then run section 5's command again with `--buffer <path>`: chunks already written are skipped |
| `Deploying program failed`                                         | the final transaction failed; most often the Program account's rent was missing (the CLI's check omits it, section 1) | fund the wallet with the Program rent and resume with `--buffer`, or close the buffer (section 8) to get its lamports back                                                                         |
| blockhash expired, `--max-sign-attempts` reached                   | congestion                                                                                                            | rerun with `--buffer`; consider `--with-compute-unit-price` (raises the fee)                                                                                                                       |
| `program show` authority is not the wallet                         | the deploy used another authority                                                                                     | `init-pool` will refuse; fix with `solana program set-upgrade-authority` before anything else                                                                                                      |
| dump hash differs from the build                                   | another binary is deployed                                                                                            | do not create a pool; redeploy the verified binary (section 7)                                                                                                                                     |
| `vigil program-check` says `program refused`                       | hash, id or cluster differ from `.env`                                                                                | read the message: it names the expected and found values                                                                                                                                           |

After any failure, `solana program show --buffers` lists what is left; nothing is lost while a
buffer exists, and its lamports come back when it is closed.

---

## 10. What this document does not prove

- No deploy was run. The costs are from the account sizes, the rate mainnet answered on
  2026-12-02, and the CLI's and loader's source read at v4.4.2; the fee count is inferred.
- The Program account's rent left in place after a close, and the buffer funded with ProgramData's
  rent, were read in source, not observed.
- `vigil program-check` was exercised on LiteSVM against the loaded binary (tests), not against a
  deployed mainnet program.
