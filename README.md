# elektron-net-photonpool

Headless, high-throughput mining pool for [Elektron Net](https://elektron-net.org), built for 1,000 to 10,000 ASIC miners.

Status: release candidate `0.2.0-rc1` for the first mainnet test. The Rust daemon (`photond`) offers solo (direct coinbase payout), PPLNS and PPS with a Stratum V1 server, a SQLite ledger, payouts (dry-run by default), a public pool page and a personal miner page. Tested on regtest against unmodified nodes with an independent attestation oracle; not yet tested on real ASIC hardware (first test: a Bitaxe on mainnet, see [`doc-elektron/guideline-release-and-bitaxe-test.md`](doc-elektron/guideline-release-and-bitaxe-test.md)). Stratum V2 is not implemented. Architecture: [`doc-elektron/guideline-photon-architecture.md`](doc-elektron/guideline-photon-architecture.md). Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Goals

- Run as a single headless daemon (config file, signals, admin API, Prometheus metrics).
- Serve Stratum V1 and Stratum V2 from one core, plus an optional compact edge protocol for farm proxies.
- Keep the mandatory per-block UTXO attestation untouched. No consensus changes.
- Minimise wasted hashes: instant tip-change propagation, unique work per miner, no duplicate shares.
- Adapt by itself: the job interval of every connection is learned from its duplicate and stale shares, and the number of candidates (work space) follows the load. First hardware test: one Bitaxe, shares accepted, a block found; simulated up to 15,000 Bitaxe-style connections (see [`doc-elektron/guideline-stratum-v1.md`](doc-elektron/guideline-stratum-v1.md)). Larger ASICs and other firmware are not tested yet.
- Optional web UI served by the daemon; the pool works fully without it.
- Optional mempool explorer in the same daemon (`[service] mode`: `pool`, `mempool` or `both`): tip, mempool, fee histogram and fee estimates, with the MEMPOOL view as the start page of the web UI. See [`doc-elektron/guideline-mempool-module.md`](doc-elektron/guideline-mempool-module.md).

## Photon protocol

A binary, Noise-encrypted protocol for miner-built templates, non-custodial coinbase payouts and an on-chain accounting commitment. The protocol, the pool session (`[photon]`, off by default) and a gateway with a Stratum V1 front end for ASICs (`photond gateway`, see `gateway.example.toml`) are implemented and tested end to end on regtest in `src/photon/`; not yet tested with real ASIC firmware. See [`doc-elektron/guideline-photon-protocol.md`](doc-elektron/guideline-photon-protocol.md). The RPC `getattestationbatch` of the node (branch `photonpool` of `elektron-net`, always available, no consensus change) attests many coinbase candidates in one call, see [`doc-elektron/guideline-batch-attestation-rpc.md`](doc-elektron/guideline-batch-attestation-rpc.md).

### What is a gateway

A gateway is a small program (`photond gateway`) that a mining farm runs next to its own Elektron Net node. The ASICs connect to the gateway with normal Stratum V1; the gateway builds the block template with the node, has the node attest the coinbase, and talks to the pool over the encrypted Photon protocol. Because the farm's own node builds the block and submits a found block itself, the pool cannot censor transactions or hold back a block, and the block reward is split in the coinbase between all Photon miners, so the pool never holds their money. The pool only keeps the accounting, publishes the payout plan and checks the gateways with spot checks. One gateway can serve several customers: a worker named `<payout address>.<worker>` is credited to that address. Miners without their own node keep using the pool's normal Stratum port.

## Operation

`systemd/` has hardened units and an installer for the pool and the gateway ([`doc-elektron/guideline-systemd.md`](doc-elektron/guideline-systemd.md)). The Photon code review with fixed and open risks is in [`doc-elektron/guideline-photon-review.md`](doc-elektron/guideline-photon-review.md).

## Tests

```text
cargo test                                  # unit tests
ELEKTROND=... test/run_all.sh               # integration steps 1-24 against regtest nodes (see the header of run_all.sh)
test/bench_bitaxe_profile.py, test/bench_dynamic_growth.py   # steady and dynamic load with Bitaxe-style miners (see the header of each)
```

The integration tests recompute every attestation independently in Python and validate candidates with the node itself. Load figures (10,000 miners, full blocks) are in [`doc-elektron/guideline-daemon-core.md`](doc-elektron/guideline-daemon-core.md).

## Quick start

See [`Quick-Install.md`](Quick-Install.md) for Docker and bare-metal setup, node configuration and connecting miners. `stack/` installs the complete stack (node, pool and/or mempool explorer, HTTPS) with one script (`SERVICE=pool|mempool|both`), see [`doc-elektron/guideline-docker-stack.md`](doc-elektron/guideline-docker-stack.md).

## Build and run

```text
cargo build --release
target/release/photond -c photond.toml check
target/release/photond -c photond.toml run
```

See [`doc-elektron/guideline-daemon-core.md`](doc-elektron/guideline-daemon-core.md) for configuration and status.

## Operator UI

`ui/` contains a dependency-free terminal-style dashboard (no build step). The public pages are a single-page app: changing between the pool and the miner view does not reload the page, so the optional background music keeps playing. The pool view lists the connected miners by device type (Bitaxe, NerdMiner, cpuminer, ... with links to the open source projects) and draws the stored pool history; the pool keeps that history for `ledger.stats_keep_days` (default 60) days. The same app runs on both ports: POOL, ENGINE (chain tip, allocator, share quality, a sanitized live event feed) and MINER are public and read only aggregated data; on the operator port (8081) an extra OPS view appears (workers with full names, blocks, ledger, console). See [`doc-elektron/guideline-admin-api-and-ui.md`](doc-elektron/guideline-admin-api-and-ui.md).

## Links

- Website: https://elektron-net.org
- X: @elektronnet, @kutlusoy
- Telegram: @elektronnet
- Main repository: https://github.com/kutlusoy/elektron-net
