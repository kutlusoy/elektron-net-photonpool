# Elektron Net: `elektron-net-photonpool` Mempool Module and Service Modes Guideline

- **Version:** 0.1 (draft)
- **Date:** December 8, 2026
- **Audience:** Pool developers and operators, explorer developers
- **Reference implementation:** [`elektron-net`](https://github.com/kutlusoy/elektron-net) - `src/rpc/mempool.cpp`, `src/rpc/blockchain.cpp`, `src/rpc/mining.cpp` (`getblocktemplate`), `src/kernel/chainparams.cpp` (`MandatoryPruneDepth`) - treat as ground truth for anything the doc references
- **Consumer:** [`elektron-net-mobile`](https://github.com/kutlusoy/elektron-net-mobile) (fee estimate fallback and transaction links through the explorer list), [`elektron-net-mempool`](https://github.com/kutlusoy/elektron-net-mempool) (mempool.space fork, AGPL-3.0, API shape and visual reference only)
- **See also:** [`guideline-admin-api-and-ui.md`](./guideline-admin-api-and-ui.md), [`guideline-public-page.md`](./guideline-public-page.md), [`guideline-docker-stack.md`](./guideline-docker-stack.md), [`guideline-photon-architecture.md`](./guideline-photon-architecture.md)

---

## 1. Purpose and decision

`photond` gets a native Rust mempool and block explorer module that shares the node connection, the chain tip watch and the web UI with the pool. The installer lets the operator choose what a deployment runs:

| Service mode | Runs | Needs |
|---|---|---|
| `pool` | Stratum, ledger, payouts, pool pages (today's behaviour) | node, wallet |
| `mempool` | explorer module and its pages only | node (read-only RPC) |
| `both` | everything, one process, one web UI, one node connection | node, wallet |

Decisions taken for this design:

1. One web UI. The page opens on the **MEMPOOL** view when the explorer module runs; POOL, ENGINE, MINER and OPS follow as further views of the same single-page shell.
2. One Rust binary (`photond`), one node connection, one RPC client. No Node.js, MariaDB or Redis.
3. Native API first. A small mempool.space compatible subset is optional, so existing links (`<explorer_url>/block/<hash>`, `<explorer_url>/tx/<txid>`, `/api/v1/fees/recommended`) keep working.
4. No consensus change and no node change (see `guideline-photon-architecture.md` section 1).
5. The explorer module is read-only and MUST NOT be able to affect the money path of the pool (section 6).
6. No Electrum protocol and no `electrs`. Wallets run their own node (`elektron-net-mobile` bundles a full validating node), so no server-side script index is needed for them. The explorer serves humans and fee data, not wallet synchronisation.

Non-goals: a port of the full mempool.space backend (statistics database, Lightning, Liquid, accelerations), any dependency on Electrum or `electrs` (section 8), any write action from the web UI.

## 2. Verified facts and constraints

These were read from the repositories and MUST be re-checked against the pinned node commit before implementation.

1. **Pruning.** Every Elektron Net node is pruned to 197,280 blocks (about 137 days at 60 s) and no archival mode exists. `getblock` for older blocks fails. Block and transaction pages are therefore limited to the retention window, and the UI MUST say so instead of showing a generic error.
2. **Existing RPC wrapper.** `src/rpc.rs` has `call`, `best_block_hash`, `chain_info`, `template`, `attestation_batch`, `proposal`, `submit_block`. The explorer module adds methods on the same client. It does not open a second connection pool to the node.
3. **Existing tip watch.** `Pool::run_tip_loop` polls the tip every `node.poll_ms` (`src/pool.rs`). The explorer subscribes to the same tip event instead of polling by itself.
4. **Existing snapshot.** `template.rs` already parses `getblocktemplate` into `Gbt` and `TxSet` (txids, fee per transaction). This is the data the projected blocks view needs, so the pool and the explorer read one copy.
5. **Route collision.** The admin API already owns `/api/v1/blocks`, `/api/v1/summary` and others (operator listener only). The mempool.space API uses `/api/v1/blocks` for chain blocks. The two MUST NOT share a path on one listener (section 4).
6. **Static routes.** `src/public.rs` lists every served file and page route explicitly. New pages and scripts MUST be added there.
7. **UI shell.** `ui/spa.js` swaps views in place (`routeOf`, `Views[name].mount/unmount`), the title bar in `ui/index.html` holds the navigation, scripts are plain files without a build step. The explorer UI follows the same rules.
8. **Explorer link today.** `api.explorer_url` and the installer variable `EXPLORER_URL` point to an external explorer, and the payout fee estimate can ask `<explorer_url>/api/v1/fees/recommended`. `elektron-net-mobile` also takes fee estimates (fallback behind its own node) and transaction links from an editable explorer list, default `https://mempool.elektron-net.org`. The compatibility subset of section 4.2 therefore keeps the mobile wallet working when the public explorer moves to `photond`.
9. **License.** `elektron-net-mempool` is AGPL-3.0. Reading its API for compatibility is fine. Copying its code or its Angular frontend into `photond` is not, unless the licensing of `photond` is decided first (open question 1).

## 3. Architecture

```
                    +--------------------------- photond ----------------------------+
 elektrond  <-RPC-> | rpc.rs (one client)                                              |
 (read-only         |   |                                                              |
  for mempool       |   +-- tip loop (pool.rs) ---- tip event ---+                      |
  mode)             |   |                                        |                      |
                    |   +-- chain/ (new)  <---- tip event -------+                      |
                    |         snapshot, projector, fee stats, recent blocks, tx lookup |
                    |   +-- template.rs (pool only) -- shares the mempool snapshot --  |
                    |                                                                  |
                    |  public listener   /  explorer API + pages + pool API + pages    |
                    |  operator listener /  the same + admin API (OPS view)            |
                    +------------------------------------------------------------------+
```

### 3.1 Cargo layout

Phase 1 adds a module `src/chain/` inside the existing crate. Once it stabilises, the crate is split into a workspace so that the explorer can also run as a separate process from the same sources:

- `photon-core`: RPC client, tip event, chain snapshot types
- `photond`: pool (Stratum, ledger, payouts, Photon) and the HTTP listeners
- `photon-explorer`: chain module and explorer routes

The split is optional and only done when the module boundary proves stable. A separate process stays possible at any time (section 6).

### 3.2 Chain module (`src/chain/`)

| Part | Content |
|---|---|
| `poller` | On every tip event: `getblockchaininfo`, `getblockheader`/`getblock` (verbosity 1) for the new block. Every `chain.mempool_poll_ms` (default 2000): `getmempoolinfo` and `getrawmempool verbose=false` plus a diff against the last txid set. Full transaction data only for new txids, with a bounded batch per cycle. |
| `snapshot` | Immutable `Arc` swapped atomically: tip, mempool counts and vsize, fee histogram, projected blocks. Readers (HTTP, SSE, WebSocket) never take a lock on the pool. |
| `projector` | Builds projected blocks from the snapshot by ancestor-aware fee rate ordering (the algorithm class of `rust/gbt` in `elektron-net-mempool`, implemented independently). Output: up to `chain.projected_blocks` (default 8) blocks of `{fees, vsize, nTx, feeRange, medianFee}`. |
| `fees` | Recommended fee rates (fastest, half hour, hour, economy, minimum) from the projected blocks, plus `estimatesmartfee` as a cross-check. |
| `recent` | Ring buffer of the last `chain.recent_blocks` (default 30) blocks: height, hash, time, size, weight, nTx, total fees, median fee, miner name from the pool registry when known. Filled at startup from the node, then incrementally. |
| `lookup` | Transaction by txid: mempool first (`getmempoolentry`, `getrawtransaction`), then confirmed within the pruning window if the node can serve it. Block by hash or height within the window. Outside the window: typed "pruned" answer. |

The `getrawtransaction` path for confirmed transactions depends on what the node offers (no `-txindex` on a pruned node, so only transactions of blocks the node can read and a `blockhash` hint). Which lookups work without an index MUST be measured against the node in phase 1 and documented here.

### 3.3 Sharing with the pool

In `both` mode the pool and the explorer share the node connection and the tip event. The mempool snapshot used by the pool for candidates (`TxSet`) is the same data as the explorer's projected block 1, plus attestation data that only the pool has. The explorer MAY show pool-specific overlays in `both` mode: blocks found by this pool, the pool's current candidate against projected block 1 (fees, nTx), time from tip to first job (`p50`, `p95` from the engine view).

## 4. API

### 4.1 Native API (v1, read-only)

Namespace `/explorer/v1/`, JSON, mounted on the public listener and on the operator listener. Rate limit and `trust_proxy` of the public listener apply (`[public] rate_per_min`).

| Endpoint | Content |
|---|---|
| `GET /explorer/v1/info` | `{modules: ["pool","explorer"], network, tip{height,hash,time}, pruneDepth, retentionFromHeight}` for the UI to decide which views to offer |
| `GET /explorer/v1/mempool` | `{count, vsize, totalFees, histogram[]}` |
| `GET /explorer/v1/mempool/blocks` | projected blocks |
| `GET /explorer/v1/fees` | recommended fee rates |
| `GET /explorer/v1/blocks?start=h&limit=n` | recent blocks (clamped to the retention window) |
| `GET /explorer/v1/block/:hash` and `/block-height/:h` | block header data and txids (paged) |
| `GET /explorer/v1/tx/:txid` | transaction detail, status `mempool`, `confirmed`, or `pruned` |
| `GET /explorer/v1/events` | Server-Sent Events: `tip`, `mempool` (count, vsize, fee summary), `blocks` (projected blocks changed) |

SSE is used instead of WebSocket, because the pool UI already uses it (`/public/v1/events`) and it needs no extra dependency.

### 4.2 Compatibility subset (optional)

With `[explorer] compat_api = true`, the **public listener only** also serves a subset under mempool.space paths: `/api/v1/fees/precise`, `/api/v1/fees/recommended` (both are called by `elektron-net-mobile`, `ExplorerClient.kt`), `/api/mempool`, `/api/v1/fees/mempool-blocks`, `/api/blocks`, `/api/block/:hash`, `/api/tx/:txid`. Purpose: existing links and the payout fee estimate keep working with `explorer_url` pointing at the pool itself. The operator listener never serves the compatibility paths, so `/api/v1/blocks` of the admin API is not shadowed.

### 4.3 Static routes

`/` (MEMPOOL when the module runs), `/pool`, `/engine`, `/miner`, `/ops`, `/block/:hash`, `/tx/:txid`, `/blocks`, plus the new scripts (`explorer.js`, `blocks3d.js`). All are added to the explicit list in `src/public.rs`.

## 5. Web UI

The shell stays one document with a persistent title bar (music keeps playing across views). The title bar adapts to the service mode, decided by `GET /explorer/v1/info` (or `/public/v1/pool` when the explorer is off):

| Mode | Title bar | `/` shows |
|---|---|---|
| `pool` | POOL ENGINE MINER (OPS) | POOL (unchanged) |
| `mempool` | MEMPOOL BLOCKS (search box) | MEMPOOL |
| `both` | **MEMPOOL** POOL ENGINE MINER BLOCKS (OPS) | **MEMPOOL** |

In `both` mode the former pool landing page moves to `/pool`. `/engine`, `/miner` and `/ops` keep their paths, so existing bookmarks and the miner links keep working.

### 5.1 MEMPOOL view (landing page)

Panes in the existing terminal style (same panes, theme and cascade as the other views):

1. **Projected blocks** next to the **recent blocks** strip, coloured by median fee rate (the central visual of the page). In `both` mode, blocks found by this pool are marked.
2. **Fees**: recommended fee rates as a small table.
3. **Mempool**: count, vsize, total fees, fee histogram chart (reuses `charts.js`).
4. **Chain**: tip height, hash, age since the last block, retention window start.
5. **Search** (title bar): txid, block hash, block height. Address search is not offered unless section 8 option 2 is built.

### 5.2 Further views

- **BLOCKS**: paged list of recent blocks within the window.
- **Block page** (`/block/:hash`): header data, miner, fees, paged txids.
- **Transaction page** (`/tx/:txid`): status, inputs and outputs when available, fee rate, position in the projected blocks when in the mempool, clear "pruned" notice outside the window.
- **POOL, ENGINE, MINER, OPS**: as in `guideline-public-page.md` and `guideline-admin-api-and-ui.md`, with links to the own block and transaction pages in place of the external `explorer_url` when the module runs.

### 5.3 Rules

- No build step and no runtime dependencies, as today. Plain JS files, the existing `Views[name]` contract (`mount`, `unmount`) and `SPA.routeOf`.
- Animations stop with `prefers-reduced-motion`. The layout follows the viewport (stacked on phones).
- Live data through one SSE connection per page, closed on `unmount`.
- The UI never sends state-changing requests.

## 6. Isolation requirements

The pool is the money path. The explorer module MUST NOT endanger it.

1. Own tokio tasks with bounded queues and bounded memory. A slow HTTP client MUST NOT block the snapshot update.
2. Readers use the swapped `Arc` snapshot only. No lock shared with Stratum, share accounting or payouts.
3. Node RPC from the explorer goes through a limiter (`chain.rpc_max_concurrent`, default 2) and never runs while a candidate build needs the node in the first 500 ms after a tip change (pool jobs have priority, see the `tip>job` latency in `guideline-photon-architecture.md`).
4. Expensive lookups (`getblock` verbosity 2, full transaction decode) are cached with a size bound and rate limited per client address.
5. A panic in an explorer task MUST NOT stop `photond` (the release profile keeps `panic = unwind`). The explorer task supervisor restarts the module and logs it.
6. `chain.enabled = false` removes the module completely, including its routes and scripts. In `pool` mode there is no behavioural change.
7. If load tests (`src/bin/loadtest.rs`) show interference, the explorer is started as its own process (`photon-explorer`, workspace split) from the same sources, behind the same Caddy.

## 7. Configuration and installer

### 7.1 `photond.toml`

```toml
[service]
# What this instance runs. Options: "pool" | "mempool" | "both". Default "pool".
mode = "pool"

[explorer]
# Options: true | false. Default: true for "mempool" and "both", false for "pool".
enabled = false
# Options: number of blocks. Default 30.
recent_blocks = 30
# Options: whole number of projected blocks. Default 8.
projected_blocks = 8
# Options: milliseconds >= 500. Default 2000.
mempool_poll_ms = 2000
# Options: whole number >= 1. Default 2.
rpc_max_concurrent = 2
# mempool.space compatible paths on the public listener (section 4.2).
# Options: true | false. Default false.
compat_api = false
```

Validation at startup: `mode = "mempool"` needs no `[pool]` payout addresses, no `[stratum]` listener and no wallet. `mode = "pool"` ignores `[explorer]` unless `enabled = true`. `mode = "both"` requires everything `pool` requires. `api.explorer_url` stays supported for external explorers. When it is empty and the module runs, the UI links to the own pages.

### 7.2 `stack/install.sh` and `stack.conf`

New variable in `stack.conf.example` (read like all other keys, no shell):

```
# What to install.
# Options: pool | mempool | both. Default pool.
SERVICE=pool
```

| Step of `install.sh` | `pool` | `mempool` | `both` |
|---|---|---|---|
| node container, `elektron.conf` | yes | yes (no wallet) | yes |
| wallet creation, address provisioning, backups, `photond.env` passphrase | yes | no | yes |
| Stratum ports, payout settings, registry reporting | yes | no | yes |
| `photond.toml` | pool sections | `[service] mode = "mempool"`, `[explorer]` | all |
| `docker-compose.yml` | node, photond, caddy | node, photond, caddy | node, photond, caddy |
| `EXPLORER_URL` default | external | own origin | own origin |
| `CREDENTIALS.txt` summary | pool | URLs only | all |

The compose file keeps the same three services in every mode, so a later switch of `SERVICE` and a re-run of `./install.sh` is an update, not a reinstall. Switching from `mempool` to `pool` or `both` runs the wallet provisioning at that point. Switching to `mempool` MUST NOT delete the wallet or the ledger and MUST warn that payouts stop.

## 8. Address pages (decision in phase 3)

Address pages need a script-to-history index, which the pruned node does not provide. Electrum and `electrs` are not used (decision 6 in section 1). Options:

1. **No address pages.** No extra storage, no extra component. Default for phases 1 and 2. Wallet users see their history in their own node (`elektron-net-mobile`).
2. **Small own index inside `photond`**, limited to the pruning window and fed from the blocks the explorer already reads (SQLite, bounded by `explorer.address_index_days`). Only if operators ask for address pages. Shows the funding and spending transactions of an address within the window and the current balance from `scantxoutset` on demand (rate limited).
3. **UTXO-only balance lookup** through `scantxoutset` for a single address, no history. Cheap, but slow on a large UTXO set, so rate limited and cached.

Recommendation: start with option 1, add option 3 for a balance box if needed, option 2 only on demand.

## 9. Phases

| Phase | Content | Exit criterion |
|---|---|---|
| 1 | Installer service modes (`SERVICE`), `[service]` config, module skeleton with poller, snapshot, `/explorer/v1/info`, `/mempool`, `/fees`. Landing page MEMPOOL with chain and mempool panes. | `mempool` mode runs without wallet and Stratum. `pool` mode unchanged (existing tests green). |
| 2 | Projector and projected blocks view, recent blocks, block and transaction pages, search, SSE, pruned notices, `both` mode navigation, pool overlays. | `both` mode shows the same data in MEMPOOL and POOL. Pool `tip>job` p95 unchanged within measurement noise (section 10). |
| 3 | Compatibility subset (including the endpoints the mobile wallet uses), decision on address pages (section 8), optional workspace split and separate process. | `explorer_url` pointing at the own origin works for all links and the fee estimate, also in `elektron-net-mobile`. |

## 10. Tests and acceptance

- Unit: projector on fixed mempool fixtures (ordering, ancestor packages, weight limit), fee recommendation from projected blocks, retention window logic, config validation per mode.
- Integration: `test/` scripts in the style of the existing steps. Regtest node with a filled mempool: projected blocks equal the node's `getblocktemplate` transaction set for block 1; a mined block moves the strips.
- Load: run `src/bin/loadtest.rs` with 1,000 simulated miners while 500 explorer clients poll and stream. Pool `tip>job` p50 and p95 MUST stay within 5 percent of the run without the explorer. The explorer clients MUST be rate limited, not the pool.
- Pruning: lookups of a block older than the window return the typed "pruned" answer and the UI shows the notice.
- Installer: dry run of each `SERVICE` value, switch `pool` to `both` and back, check that the wallet and ledger remain.

## 11. Checklist

- [ ] `[service]` and `[explorer]` config with validation per mode
- [ ] `SERVICE` in `install.sh` and `stack.conf.example`
- [ ] `src/chain/` poller, snapshot, projector, fees, recent, lookup
- [ ] `/explorer/v1/` API and SSE, rate limited
- [ ] Routes and scripts added to the list in `src/public.rs`
- [ ] MEMPOOL view, block and transaction pages, search
- [ ] Title bar and `routeOf` adapt to the service mode, `/pool` route in `both` mode
- [ ] Isolation requirements of section 6 verified by the load test
- [ ] Compatibility subset on the public listener only, checked against the explorer calls of `elektron-net-mobile`
- [ ] Docs: update `guideline-admin-api-and-ui.md`, `guideline-public-page.md`, `guideline-docker-stack.md`, `README.md`, `CHANGELOG.md`

## 12. Open Questions

1. License of `photond`: is it kept compatible with the AGPL-3.0 of `elektron-net-mempool` in case logic or assets are taken over, or does the explorer stay a clean-room implementation of the API shape only?
2. Which confirmed-transaction lookups work on the pruned node without an index (phase 1 measurement)?
3. Should the compatibility subset (4.2) be enough to retire the separate `elektron-net-mempool` deployment (and with it the `electrs` profile) on the public site, or does it stay in parallel for a transition?
4. One process or workspace with two binaries in the final form (decided by the load test in section 10)?
5. Should mempool-only deployments expose the operator listener at all?
