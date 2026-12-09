# Changelog

## Unreleased

Pool
- Braiins OS+ (user agent `bosminer-plus-tuner/...`) is recognised as "Braiins OS" and listed with the other Braiins agents instead of as an unknown device.

Docker
- The node branch is configurable and defaults to `main` (the former default `photonpool` does not exist in `elektron-net`, so the build failed). `ELEKTRON_REF` and `ELEKTRON_REPO` are read from `stack.conf` (stack installer) or from the environment (`docker-compose.yml`), for example `ELEKTRON_REF=DOAPQ` for the post-quantum node.

Mempool explorer (`photond`, phase 1 of `doc-elektron/guideline-mempool-module.md`)
- New service modes: `[service] mode = "pool" | "mempool" | "both"` (default `pool`). `mempool` runs the explorer alone: no wallet, no Stratum, no payouts and no operator listener, only `[node]`, `[pool] network`, `[public]` and `[explorer]` are read. `both` runs pool and explorer in one process.
- New `[explorer]` section (`enabled`, `poll_ms`, `histogram_secs`, `rpc_max_concurrent`). The module has its own node connection, follows the tip and the mempool, and keeps an immutable snapshot with the mempool totals, a fee histogram and fee estimates (`estimatesmartfee`, minimum fee as fallback). It shares no lock with the pool.
- New read-only API `/explorer/v1/`: `info`, `mempool`, `fees` and `events` (Server-Sent Events, at most 1,000 open streams). On the public listener it is rate limited like `/public/v1/`.
- Web UI: new MEMPOOL view (chain, mempool, fees, fee histogram, live). With the explorer module it is the start page (`/`) and the pool view moves to `/pool`; the title bar adapts to what runs. A pool-only instance behaves as before.
- `stack/install.sh`: `SERVICE=pool|mempool|both` (default `both`). The default `both` means that an update of an existing stack with `./install.sh` moves the pool page to `/pool` and starts the explorer; set `SERVICE=pool` in `stack.conf` to keep the old behaviour. `mempool` writes a node configuration without wallet, skips the wallet steps and the Stratum firewall rules.

Mempool explorer, dashboard, blocks and transactions (phase 2a, first part)
- Dashboard: a blocks strip with the projected blocks (what the node would mine next, ordered by ancestor package fee rate), the chain tip with the time since the last block, and the last 30 confirmed blocks, each with a segmented fill level and a neon color by median fee rate. Boxes for the fee estimates, the difficulty epoch (progress and expected change), the halving, the mempool and the chain, a fee histogram and a table of the latest blocks. On a phone the table turns into labelled cards and no column is dropped.
- Block page `/block/<height or hash>` (header, mining figures, coinbase outputs, paged transactions with inputs and outputs, previous and next block) and transaction page `/tx/<txid>` (status, confirmations, fee and fee rate, inputs and outputs with spent state, mempool relations, likely projected block, scripts and raw hex). Search for a height, a block hash or a transaction id. A block the node has pruned still shows its header.
- New API: `/explorer/v1/mempool/blocks`, `blocks`, `difficulty`, `block/<id>`, `block/<id>/txs`, `tx/<txid>` and `search`. Nothing is stored yet: a confirmed transaction is found through the node's own index, a block hint (`?block=`, set by the links of the block page) or the newest 10 blocks. Address pages follow with the address index.
- `[explorer] projected_blocks` (default 8). The prune depth shown follows the network (mainnet and testnet4 197,280, testnet 300, regtest 100) and test networks carry a warning that the difficulty forecast is only a rough guide (minimum difficulty blocks).

Mempool explorer, cockpit, languages and post-quantum (phase 2a, second part)
- Dashboard cockpit: from 900 px it fits one screen (strip, mempool, projected block, network) with pane-internal scrolling; on a phone one pane at a time with the tabs MEMPOOL, BLOCK and INFO. The long table of latest blocks is replaced by the page `/blocks`.
- Treemap of the projected block (area = weight, color = fee rate, outline from 8,000 WU) and the page `/mempool-block/<n>` (mempool.space path) with the 50 highest fee rates. New API `/explorer/v1/mempool/blocks/<n>` and `/explorer/v1/blocks/<height>`.
- Runtime translation (`i18n.js`, `lang/de.js`): language selector in the title bar, browser language as default, English fallback. German is the first additional language.
- Post-quantum: PQ outputs (witness v2, 40-byte program) and their spends carry a PQ badge, witness item sizes and per-transaction and per-block PQ sums; a PQ spend before activation is flagged as nonstandard. New `[explorer] pq_activation_height` (default -1) and `pq` in `/explorer/v1/info`. Tested against a DOAPQ regtest node.

Mempool explorer, history and address index (phase 2a and 2c)
- SQLite store (`[explorer] db_path`, default `explorer.db`, empty switches it off): the block history is kept for good, the transaction and address index for the blocks the node still has. At the first start the tip is stored, new blocks follow at once and the retained window is read back newest first (`backfill_blocks_per_min`, default 600). Reorgs are rolled back, pruned blocks lose their index rows and keep their history row.
- Address page `/address/<address>` (balance, received, spent, history with the change per transaction, unspent outputs, indexing progress) and API `/explorer/v1/address/<address>`, `/txs` and `/utxos`; addresses link from every input and output, the search resolves them. A confirmed transaction in the index opens without a block hint, a pruned block shows its stored key figures. `[explorer] index_addresses` (default true) can turn the address rows off.
- `stack/install.sh` writes `[explorer] db_path = "/data/explorer.db"` (the volume of the ledger), so the history survives updates.
- Post-quantum: a spend is also recognized by the shape of its witness (7,856 B signature plus 32 B key) where the node gives no prevout; the transaction page says whether the script or the shape recognized it. Gold PQ badge, gold frame and count chip on blocks with PQ activity on the strip, gold outline for heavy transactions in the treemap. New API `/explorer/v1/pq/blocks`.
- Address check: the address page can compare the index with the node's UTXO set (`scantxoutset`, `/explorer/v1/address/<address>/check`): match, older outputs outside the index, or a mismatch. Scans run one at a time, are cached for 60 s and only on request.
- TRON look: light grid floor, light trail along the blocks strip, corner brackets in the theme colors, turning identity disc at the tip, scan line over projected blocks, wire edges in the treemap. Animation stops with `prefers-reduced-motion`.
- Mining page `/mining` and graphs page `/graphs`: hash rate, difficulty, block interval, block fill, fees, transactions, PQ spends and, from a new minute sample of the mempool (kept 60 days), pending transactions, size and fees; ranges 6h to all; miner ranking by coinbase text or payout address. API `/explorer/v1/graphs`, `/graphs/mempool` and `/mining`. The store keeps the coinbase address per block now.
- Menu: the two main entries MEMPOOL and MINING POOL with a section row (DASHBOARD, BLOCKS, NEXT BLOCK, or POOL, ENGINE, MINER, OPS) below the title bar.

Pool (`photond`)
- New network `testnet4` (`pool.network`, `gateway.network`): chain name `testnet4`, address prefix `tbe`, attestation rules from height 1. Before this the pool refused a node on Testnet4 ("node is on chain testnet4"), because only the older `testnet` (chain `test`, from height 260) was known. `testnet4` is the recommended test network; `testnet` still works.
- Payouts that need more coins than one transaction takes: the node refuses a transaction above the standard weight of 400,000 WU (about 1,470 inputs with normal signatures, 48 with post-quantum signatures). A payout the wallet refuses for its weight is split into two of about the same total and each is sent on its own, again and again (the refused attempt is taken back without a trace in the payout history); an account that alone needs more coins than fit waits until the coins are merged. Above `payout.consolidate_above_coins` spendable coins (default 200, 0 = never) the smallest coins are merged into one with `sendall` (`consolidate_batch` at a time, halved while the node says it is too big, `consolidate_max_txs` transactions per run). Before this the whole run stopped at the first refused payout and tried the same payout again in every run. Test against a real node: `elektron-net` `test/functional/mining_pool_payout_weight.py` (`POOL=photonpool`): 40 miners owed 24 coins from 3,360 small coins are paid by two transactions of 1,201 inputs, then 800 coins are merged.
- Solo candidates from one batch call: the solo accounts that were seen lately are built together with `getattestationbatch` (500 accounts per call) instead of one `getblocktemplate` and one full block proposal per account. The accounts share one copy of the transactions, the coinbase is rebuilt locally and compared with the node's, and `pool.spot_check` candidates per call are validated by the node with a block proposal. Measured with 99 solo accounts and a mempool of 6,000 mixed transactions (3,000 of them the size of a post-quantum payment): all miners hold the new job after 0.8 to 0.9 s instead of 25 s (stale work per miner and block 0.85 % instead of 22.6 %), 8 node calls per block instead of about 324, node CPU for 6 blocks 4.5 s instead of 183 s, pool memory 145 MB instead of 4.6 GB. Results: `elektron-net` `doc-elektron/benchmark-results-pq-pool-load.md`.

Mempool explorer, block map, flow diagram and API completion
- Transaction page: flow diagram of inputs, outputs and fee with hover cards, and a Details view (witness, nSequence, scripts). Block page: block strip with the selected block marked, transaction map with hover cards and filters (RBF, version, script types, consolidation, batch payment, OP_RETURN, PQ). New `/explorer/v1/block/<id>/cells`.
- One primary menu row (mempool, pool, engine, miner) with the mempool sections below it.
- mempool.space API: block header, txid by index, extended block with `extras`, block summary, `blocks-bulk`, merkle and merkleblock proofs, bulk `outspends`, `transaction-times`, RBF history, full RBF replacements, address summary, reward stats, block at timestamp, fees, rewards and sizes per period, pool pages, `statistics` and `backend-info`.

## 0.2.0-rc1 (release candidate for the first mainnet test)

Pool (`photond`)
- `test/sim_asic.py`: a simulated miner (standard library only, pure Python SHA-256d) that follows the announced extranonce size, asks for a low difficulty and submits the shares it finds, to try the pool with a given user agent (`python3 sim_asic.py HOST PORT ADDRESS.WORKER --agent bmminer/2.0.0`). A script that does not hash can never deliver a share.
- Extranonce mode checked with the real cgminer 4.11.1 (subscribe accepted, merkle root equals the pool's) and under load (15,000 connections, 2,500 shares per second: no difference to header only mining; one share costs 2.67 us instead of 0.19 us). `loadtest --en2`, `AGENT` and `EN2` for `bench_stratum_fanout.py`. An agent of the list that is in extranonce mode needs four quick ends (not two) before it is tried without.
- Automatic mode fallback: an address and user agent whose connections end without a share twice in a row within 15 s are tried with the other mode (header only mining or extranonce space) on the next connection; a connection with a share pins the mode that worked. Refused authorizations do not count. Test: `test/step40_mode_fallback.py`.
- Extranonce mode for ASIC firmware (cgminer family: Antminer, Whatsminer, Avalon): agents in `[stratum] extranonce_agents` get `extranonce1` (4 bytes) and `extranonce2_size = 4`; the pool puts the 8 bytes behind the attestation hash inside the attestation output of the coinbase, which the node ignores (the attestation is computed without that output), and checks every share with the extranonce the miner submitted. Verified on the node (accepted, also by a node without the batch RPC; a flipped hash bit is rejected) and with a cgminer-like test client through the pool (`test/step39_extranonce_mode_asic.py`); not yet with real ASIC firmware. Details: `doc-elektron/guideline-stratum-v1.md`.
- Firmware compatibility from source: cgminer, Bitmain bmminer, sgminer, bfgminer and cpuminer refuse `extranonce2_size = 0`, ESP-Miner and the NerdMiner fork accept it (`test/step38_firmware_handshake_matrix.py`, table in `doc-elektron/guideline-stratum-v1.md`). The pool page says which firmware works.
- Log of sessions that ended without a share: at most three lines per minute (then a count), each with what the miner sent before it left (`configure(min-bits N, mask M), subscribe, ...`), so the handshake that a foreign firmware does not accept can be read from the pool log alone.
- NerdMiner: the subscribe answer carries a non-empty extranonce1 label for the agents in `label_extranonce_agents` (default `nerdminer`, `han_solominer`), because that firmware aborts with "Work aborted" on an empty one; extranonce2_size stays 0 and the label is never part of the coinbase. The log now names sessions that ended without a share (with the user agent) and refused authorizations with the reason. Test: `test/step37_nerdminer_handshake.py`.
- Pagination for every list that grows: miner page (pending credits, payouts, blocks found, workers), pool page (blocks, payouts, devices) and operator page (miners, blocks), 20 rows per page with a bar `1-20 of 137  ‹ newer  older ›`. New data: `creditsTotal` and `/public/v1/account/<address>/credits`, `blocksTotal` and `payoutsTotal` in `/public/v1/pool`, `offset` for `/public/v1/blocks` and `/payouts`.
- Miner page: all blocks found and all payouts of an address, page by page (`‹ newer` / `older ›`, 20 per page); the account view carries the first page and the totals (`blocksTotal`, `blocksByMode`, `blocksByStatus`, `payoutsTotal`, `payoutsSum`), further pages come from `/public/v1/account/<address>/blocks` and `/payouts` (`offset`, `limit` up to 100). The pending list shows up to 150 credits. Test: `test/step36_account_pages.py`.
- Registry: the log now also says when an explorer accepted a report (`registry: block <hash> reported to <explorer>: attributed`).
- Engine view: block announcements that arrive together (the same block found in two modes, several blocks at once) stack under each other instead of overlapping.
- Payouts no longer fail on a chain without fee estimates (`Fee estimation failed. Fallbackfee is disabled`): the pool takes the fee rate from the explorer (`explorer_url`, `/api/v1/fees/recommended`, one-hour target, at least 1 sat/vB), falls back to 2 sat/vB (`payout.fee_rate_fallback`) and still honours a fixed `payout.fee_rate` (`PAYOUT_FEE_RATE` in the stack). After a failed payout run the pool waits at most 8 times the interval before it tries again (was 64 times).
- Payout schedule on the pages: `/public/v1/pool` reports `payout` (dry run or live, interval, next and last run). The pool page (Modes pane) and the miner page (Balance pane) show it, with a warning while payouts are in dry run.
- Block attribution through the Elektron Net registry: the pool reads `mempools.txt`, reports every block it found to the listed explorers and answers their call back at `/api/pool/identity/confirm` (true only for its own recent blocks). `[registry]` in `photond.toml`, `REGISTRY_REPORTING` in `stack.conf`; the name is the pool name, so `POOL_NAME` and `DOMAIN` must match the line in `pools.txt`. Guideline: `doc-elektron/guideline-pool-registry-reporting.md`, test: `test/step34_registry_reporting.py`.
- Search and AI visibility: readable tab titles (`Photon Pool for Elektron Net | Fast SHA-256d Mining Pool`, `Engine | ...`), description, Open Graph, Twitter card and JSON-LD metadata, `/robots.txt` and `/llms.txt` (what Elektron Net and Photon Pool are, the public API, how to mine).
- Release name `v<node>-p<pool>` (for example `v4.0.6-p0.2.0-rc1`, a full release `v4.0.6-p0.2.0`): the node part is `NODE` in `src/version.rs`, the pool part is `version` in `Cargo.toml`. Both APIs report it as `release`; the web footer shows it together with links to Elektron Net, Elektron Mobile, Elektron Mempool, the website and X.
- PPLNS end-to-end test (`test/step33_pplns_scenarios.py`): encrypted wallet and passphrase, wrong passphrase, shares, fee split, maturity, payouts, restart, 120 accounts in batches, orphaned block, minimum payout. Fixes found by it: shares were rejected when the node signalled a version bit inside the miner rolling mask; `payableAccounts` ignored the minimum payout.
- Stratum V1 server with vardiff, version rolling, empty `extranonce1` and `extranonce2_size = 0`, lock-free work allocation; 15,000 simulated connections on one 4-core box in 115 MB RSS.
- Payout modes solo (direct coinbase payout, no fee), PPLNS and PPS in one pool; mode per port or `m=` in the password; PPS paused until the wallet reserve is funded.
- SQLite ledger, maturity tracking (101 confirmations), batched `sendmany` payouts with crash recovery, dry-run by default, encrypted wallet support.
- Depth view in all three web pages: a pane can be maximized (button, double-click on its title, click on a pane in the background, Esc to go back); the other panes recede in 3D and blur.
- Interactive neon charts in the maximized panes (hashrate, latency, share quality, worker distribution, blocks, payouts) with draw-in animation and hover read-out, and sortable table columns (click a header): `ui/charts.js`.
- Optional background music in all three pages (`ui/music.js`): an original generative dark-synth score synthesized with the Web Audio API (no audio files), about 10 min 10 s before it loops, with play, pause, stop and volume controls in the title bar. It only starts after a click.
- Background music from audio files: put mp3/ogg/... files into `music/` (mounted into the container, `music_dir` for bare metal) and the player in the title bar plays them as a looping playlist (previous, next, play, pause, stop, volume) with a credit tooltip from `music/playlist.json`. Audio files and the playlist stay out of git (license). Without files the built-in generated score is used.
- Bitaxe (ESP-Miner) support found by the first hardware test: fresh jobs marked clean for the agents in `[stratum] clean_work_agents`, job cadence from `version_space_bits` (default 5), a duplicate share triggers a new job, and jobs are kept for 10 s so that late shares are found (first result: 98.8 % duplicates, then 83 % "job not found").
- Self-adjusting pool: the job interval of every connection is learned from its duplicate and stale shares (`[stratum] adaptive_jobs`, `adaptive_min_interval_ms`), and the number of candidates in use follows the work demand (`[pool] autoscale_candidates`, `min_candidates`; the Docker stack now provisions 512 pool addresses). Measured with simulated Bitaxes up to 15,000 connections without overlapping units.
- Music resumes at the first click or key press of the next visit (same track and position) when it was playing; pause and stop switch that off. History by device type (one line per Bitaxe, NerdMiner, ... in the history pane, `/public/v1/history/devices`, `[ledger] device_history_minutes`, default 5), kept for `stats_keep_days` like the pool history.
- Public pages as a single-page app (router, views, view transitions): the music keeps playing when changing between the pool and the miner view. Device list by user agent (Bitaxe, NerdMiner, cpuminer, ... with links and the open source star, best share per device type) in the public and operator UI and APIs (`/public/v1/devices`, `/api/v1/devices`), and stored pool history (`/public/v1/history`, `[ledger] stats_keep_days`, default 60, older samples are deleted) with a range switch. Only the data API is rate limited.
- One app on both ports: the operator page is merged into the single-page app. POOL, ENGINE and MINER are served on the public port from aggregated data and a sanitized event feed (`/public/v1/engine`, `/public/v1/events`); the OPS view (workers, blocks, ledger, console) is loaded only where the admin API answers. The old `app.js` and `public.html` are replaced by `ops.js`, `engine.js` and `index.html`.
- Slow miners (CPU, small devices) no longer get dropped: vardiff also runs on the job timer and lowers the difficulty 32-fold when a window brings no share, and every connected miner counts as online (before, a miner that found no share for 2 minutes showed as offline and was closed by the idle timeout).
- ENGINE view with a live 3D scene next to the event feed (Three.js r149, MIT, vendored in `ui/vendor/` and loaded only for that view; light 2D scene when WebGL is missing): node with rays and sparkles at the horizon, a stream of photon fire, attestation ring, block template assembled from the candidates, allocator units, share check gate, miners and Photon gateways, all driven by real counters. The public engine data now carries aggregate Photon numbers (gateways, channels, shares, checks) and share counts; device groups are capped (24 unknown names, rest "Other").
- Node RPC hardened after an external review (the patch mechanism of the Docker setups, `PHOTON_NODE_PATCHES` and `NODE_PATCHES`, is gone because the node branch contains the code): overflow-safe summing, a budget over the whole request (400,000 outputs, 8 MiB of scripts), the per-candidate work runs outside `cs_main`, at most two parallel calls, coinbases above half a block are refused. New tests `step28` (limits, responsiveness), `step30` (blocks mined through the real pool in pool and solo mode are accepted by an unpatched node) and `step29` (an unpatched node accepts the blocks, wrong attestations are rejected). See section 6b of `guideline-batch-attestation-rpc.md`.
- The Docker setups build the node from the branch `photonpool` of `elektron-net`, which contains the `getattestationbatch` RPC (always available, no node option); `ELEKTRON_REF` goes back to `main` once it is merged there. A node without the RPC makes the pool fall back to one `getblocktemplate` call per address.
- Load test `test/load_mainnet_utxo.py` of the batch RPC with a UTXO set of up to 10 million outputs and 2000 mempool transactions: latency about 0.1 s for up to 512 candidates and 0.35 to 0.45 s for 4096, independent of the size of the set, `cs_main` held about 100 ms per call; results in section 6c of `guideline-batch-attestation-rpc.md`.
- Job pace: the shortest job interval keeps its default of 200 ms and grows with the number of connections so that `max_jobs_per_sec` (default 50,000) is never exceeded. A trial with 25 ms made a Bitaxe slower (0.28 to 0.4 TH/s against 0.6 to 0.8), because every fresh job is a clean job for it; the defaults were restored. The pool learns per device type (hash rate, job interval, clean jobs, kept in the ledger, `/api/v1/learned`) and starts new connections of that type with it, else with a typical rate of the chip named in the user agent.
- Public pool page and personal miner page on a separate listener with rate limiting; terminal-style operator UI and read-only admin API.
- Candidate backends: `gbt` (one `getblocktemplate` per payout address, unmodified node) and `batch` (`getattestationbatch`, node branch `photonpool`), `pool.backend = auto`.
- Photon protocol (`src/photon/`): framing, messages, Noise transport, payout plan, accounting tree, coinbase check, share verifier, pool session (`[photon]` in `photond.toml`, off by default) and `photond gateway` with a Stratum V1 front end for ASICs (`gateway.example.toml`) and a CPU miner for tests. The first Bitaxe test uses the normal pool Stratum port.

Node RPC (branch `photonpool` of `elektron-net`)
- `getattestationbatch`: one call attests many coinbase candidates (about 0.07 ms per candidate). Only code is added, no consensus code path is changed. Always available in that node, no option. The reference diff of the source changes is `test/photonpool-node.patch`.

Docker
- `docker-compose.yml` (node and pool) and `stack/` (node, pool, Caddy with HTTPS, encrypted wallet). The node is built from the branch `photonpool` of `elektron-net` (back to `main` once the code is merged there).

Tests (`test/`)
- 20 integration steps, a spot check load test with simulated gateways (`test/load_spotchecks.py`, `photond photon-load`) against unmodified regtest nodes with an independent Python attestation oracle, 61 Rust unit tests, a differential test of the batch RPC and a full-block load simulation (11,000 transactions per block, 10,000 miners).

Photon spot checks
- Per-tip budget (`max_checks_per_tip`, default 8) and concurrency limit (`max_concurrent_checks`, default 2); a node that cannot answer makes a check inconclusive instead of failing the gateway; the gateway splits large attestation requests below the node's 32 MB RPC limit. Load figures in `doc-elektron/guideline-photon-protocol.md` section 14c.

- Gateway trust is remembered per address and per payout script (kept in the ledger), spot checks are selected proportionally to each gateway's own probability, a payout script is banned for an hour after three failed checks.

- One gateway serves several payout addresses: Stratum users `<payout address>.<worker>` get their own Photon channel (`max_channels_per_connection`, default 64), each owner verifies its own credit.

- Gateway reconnects to the pool with backoff, keeps ASICs working on the plans it holds, re-opens its channels and re-announces the template; fatal errors (wrong key, ban, protocol mismatch, failed proof) are not retried. The pool saves share aggregates and trust on `SIGINT`.

Review and operation
- First review pass over all Photon code (`doc-elektron/guideline-photon-review.md`). Fixed: announced difficulty was trusted (a gateway could have earned credit without work), unbounded memory per connection, a panic aborting the whole pool (release profile now unwinds), no per-address connection limit, quadratic trust-book pruning, unlimited proof requests, IPv6 trust evasion. Robustness tests for the decoders.
- `systemd/`: units for pool, gateway and node, sysusers file, installer (`DESTDIR` supported).

- Protocol guideline: prior art section (DATUM, Stratum V2 Job Declaration, P2Pool) and an analysis of where the accounting commitment lives, header growth (factor 1.45 if it were in the header) and the effect of pruning; the payout outputs, not the commitment, are the real UTXO growth risk.

- Photon payout plans (rules version 2): everybody with a credit is paid, no minimum amount, parts per billion instead of per million, at most `max_outputs` (default 200) per block with the smaller credits taking turns above that. The node RPC reserves block weight for the largest coinbase of a request (a full block with a 128-output coinbase would otherwise exceed the weight limit). Capacity limits are documented in the protocol guideline (6.3); the gateway warns when a job exceeds the 16 KB line limit of ESP32 miners.

- Gateway: every unit of work gets all 16 version bits (5.5 times less Stratum traffic to the ASICs with a 200-output coinbase: 94 instead of 518 Mbit/s for 1,000 ASICs of 200 TH/s, measured with simulated ASICs), and the number of coinbase variants follows the hash rate of the attached ASICs automatically (`max_variants`).

- Protocol guideline: section 7.2 explains UTXO set growth (created minus spent outputs), when it shrinks (merging payouts), what the plan does to it and what operators can monitor.

- Test at the node: the cost of validating and attesting a block stays the same while the UTXO set grows 31-fold, and follows the number of transactions (`step23`).

- `systemd/Caddyfile.example`: Caddy with automatic HTTPS in front of the public pool page for installations without Docker, documented with the matching `[public]` settings.

- All configuration files list every option with its default and the accepted values in comments (`photond.example.toml`, `gateway.example.toml`, `docker/photond.docker.toml`, `docker/elektron.conf`, `stack/stack.conf.example`, the systemd environment templates). Tests check that the examples load, that every option of the code is documented in them and that the defaults they show are the real ones. Fixed in the pool example: the spot check budget had been written under `[payout.pplns]` instead of `[photon]`.

Mempool explorer, pool names from the registry
- Registry side of the explorer: `pools.txt` is synced every 15 minutes with a disk cache, pools report found blocks to `POST /api/v1/pool-registry/report` and a block is attributed only after the pool confirmed it on its registered url (`/api/pool/identity/confirm`). Reports for blocks the node does not know yet are retried for 30 minutes. The name is stored per block hash.
- Pool names show on the blocks strip, the block page (REGISTRY badge) and as first choice in the miner ranking, before the coinbase tag and the payout address. `/explorer/v1/blocks` and `block/<id>` carry `pool`, `mining` lists `kind` `pool`.
- New `[explorer] pool_names` (default true); the registry url is `[registry] url`.

Mempool explorer, block and transaction animations
- A newly found block materializes on the strip with a glitch and a light flash and the tip column pulses; the animation resumes at the elapsed time when the strip re-renders. The pane of the projected block no longer keeps the old transactions after a block was mined.
- The treemap of the projected block animates changes: new transactions fade in with a neon glow, kept ones glide to their new place, mined or replaced ones dissolve, a scan line crosses the block once, and the first drawing builds up cell by cell. Identical content or a resize only repaints. All of it stops with `prefers-reduced-motion`.

Mempool explorer, forks and replaced blocks
- A reorg now keeps the replaced blocks: their key figures go to the `stale` table of the store before the rows are removed. New `GET /explorer/v1/chaintips` returns the branches the node knows (`getchaintips`, status, length, fork height) and the replaced blocks of the history.
- The block page marks a block that is not on the best chain (`stale` in `block/<id>`, confirmations below 0) with a REPLACED BLOCK box and a link to the winning block at that height. The page `/blocks` lists forks and replaced blocks, the dashboard strip marks a confirmed block whose height saw a replacement with a FORK chip.
- German time spans read "vor 4m" (translation key `{t} ago`).

Mempool explorer, unconfirmed transactions of an address
- The address page has an UNCONFIRMED box (transaction, first seen, fee rate, change, RBF marker) and a "pending change" line in the balance box; it refreshes every 10 s and reloads the history when a transaction confirms. `GET /explorer/v1/address/<address>` carries `pending`.
- A background table follows the mempool (new transactions read once, mined or dropped ones leave, at most 30 reads per 2 s, nothing above 50,000 transactions) and only runs with the address index. While it is still catching up the page says how far it is.

Mempool explorer, RBF and CPFP
- Replaced transactions: a transaction that leaves the mempool unmined while another one spends its inputs is recorded (30 days, table `replaced`). New page `/rbf` (menu REPLACED) and `GET /explorer/v1/rbf`; a replaced transaction opens with the old and the new fee rate and the replacement, a replacing transaction lists what it replaced, and full RBF (the old one did not signal) is marked. Signalling is read from the input sequences where the node no longer reports `bip125-replaceable`.
- CPFP: the transaction page of an unconfirmed transaction lists its ancestors and descendants with their fee rates and shows the own, the package and the effective fee rate (`mempool.cluster`). The fee rate of mempool transactions is now filled in, so the projected-block estimate works for them.

Mempool explorer, difficulty and halving page
- New page `/difficulty` (menu DIFFICULTY): progress and forecast of the difficulty adjustment with the block time of the running epoch, the halving countdown with the next six halvings, the supply issued by the subsidy schedule against the maximum, a chart of the difficulty at each adjustment and the table of past adjustments (change and duration of each epoch) from the history store.
- New API `GET /explorer/v1/difficulty/history`; `GET /explorer/v1/difficulty` gained `epoch.startTime`, `blockTime`, `targetBlockTime` and `halving.era`, `issued`, `maxSupply`, `schedule`.

Mempool explorer, display settings
- Three selects next to the language select: theme (the same themes as the terminal `theme` command), amount unit (ELEK or lepton) and time zone (UTC or the browser's). The choice is kept in this browser and redraws the current view. Amounts, dates, the clock and the chart labels follow it; the pool pages keep ELEK and UTC.
- German label of the block subsidy is now "Reward".

Mempool explorer, broadcast
- New page `/broadcast` (menu BROADCAST): paste a signed transaction as hex and send it through the node (`sendrawtransaction`). The node applies its own relay rules; its refusal (code and reason) is shown as it is. A success links to the transaction page.
- New API `POST /explorer/v1/tx` (body: the hex, or `{"hex": ...}`; answer `{txid}`, or 400 `{error, code}` with the node's reason, 413 above 200 kB, 503 when switched off). Covered by the request rate limit of the public listener.
- `[explorer] broadcast` (default true) switches it off; `/explorer/v1/info` reports it as `broadcast`.

Mempool explorer, fiat display
- Third choice in the unit select (next to ELEK and lepton): amounts in a currency. The price of one ELEK is fixed by the operator or read from a JSON url; a fixed rate is the fallback while the url does not answer. A rate read from the url is dropped after 6 hours without a successful read.
- New `[explorer]` keys `fiat_currency` (empty switches it off), `fiat_rate`, `fiat_url`, `fiat_path` (dotted path to the number in the JSON) and `fiat_refresh_secs` (default 600). New API `GET /explorer/v1/fiat` (`{currency, rate, time}`, `null` when off), also in `/explorer/v1/info` as `fiat`. Open pages read the rate again every 5 minutes.
- Fiat values are shown only; fee rates stay in lepton per virtual byte.

Mempool explorer, mempool.space compatible API
- A subset of the mempool.space REST API under `/api/`, so tools written for it work against this node: `v1/fees/recommended`, `v1/fees/mempool-blocks`, `v1/difficulty-adjustment`, `mempool`, `blocks/tip/height`, `blocks/tip/hash`, `block-height/:h`, `block/:hash`, `block/:hash/status`, `blocks[/:height]` and `v1/blocks[/:height]`, `tx/:txid` (`?block=<hash>` as hint), `tx/:txid/status`, `tx/:txid/hex`, `POST tx` (raw hex, answer the txid as text; switched off with `[explorer] broadcast = false`), `address/:addr` and `address/:addr/txs`. Amounts are leptons where mempool.space says satoshi.
- All `/api/` paths except the registry callback `/api/pool/` count against the per-IP request limit.

Mempool explorer, fee estimation, full compatible API, exports, API page
- `GET /api/v1/fees/target/:n` (1 to 1008 blocks): the cheapest of the first n projected blocks, the estimate of the node, and the larger of both as `recommended`. `/api/v1/fees/precise` added.
- More of the mempool.space API: `mempool/txids`, `mempool/recent`, `block/:hash/{txids,txs,raw}`, `tx/:txid/{raw,outspends,outspend/:vout}`, `v1/cpfp/:txid`, `address/:addr/{utxo,txs/chain,txs/mempool}`, `v1/validate-address/:addr`, `v1/mining/{pools,hashrate,difficulty-adjustments}`, `v1/replacements`, `v1/prices`, `v1/historical-price` and the WebSocket `/api/v1/ws` (`want` for `blocks`, `stats`, `mempool-blocks`).
- CSV exports under `/explorer/v1/export/`: `graphs.csv`, `mining.csv`, `blocks.csv`, `address/:addr/txs.csv`; a CSV link sits on the graphs, mining, blocks and address pages. Text fields that a spreadsheet would read as a formula are defused.
- Browser notifications: a WATCH button on the transaction and address pages and a page `/alerts` (menu ALERTS). The browser notifies when a watched transaction confirms (and reaches 6 confirmations), is replaced or dropped, or when a watched address receives or spends. The list and the history stay in the browser (`localStorage`), the page polls the public API every 30 seconds while a tab is open; nothing is stored on the server. Up to 20 items.
- Treemap: transactions of 8,000 WU or more (the size class of a post-quantum payment) are filled gold instead of only outlined; the legend text changed in all languages.
- New page `/api-docs` (menu entry API) lists every public endpoint.
- `cargo clippy` warnings of the explorer module cleared.
- Docker: profile `explorer` (explorer alone, `docker/photond.mempool.docker.toml`), `HEALTHCHECK` in the image, Caddy block for the explorer domain.

Mempool explorer, more languages
- The explorer is translated to Turkish, Spanish, French, Italian, Portuguese, Dutch, Polish, Russian, Swedish and Greek (`ui/lang/<code>.js`, 369 texts each, same keys as the German file). The browser language picks one on the first visit, the select next to the clock changes it; a missing text falls back to English.

Mempool explorer, narrow screens
- The status line wraps onto several rows on a phone instead of scrolling sideways with a hidden scrollbar, so no item is cut off.
- Labels of the card layout of tables (for example REWARD, DATE in the halving schedule) no longer break in the middle of a word.

Known limits
- No real ASIC hardware test yet (first one: Bitaxe, see `doc-elektron/guideline-release-and-bitaxe-test.md`), Stratum V2 not implemented, no mainnet-scale benchmark, Docker images not yet built in CI.
