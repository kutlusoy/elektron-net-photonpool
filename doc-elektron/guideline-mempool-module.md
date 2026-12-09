# Elektron Net: `elektron-net-photonpool` Mempool Module and Service Modes Guideline

- **Version:** 0.3 (draft, phase 1 implemented, full explorer scope decided)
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
5. The explorer module MUST NOT be able to affect the money path of the pool (section 6). It is read-only, except the optional broadcast page (decision 11).
6. No Electrum protocol and no `electrs`. Wallets run their own node (`elektron-net-mobile` bundles a full validating node), so no server-side script index is needed for them. The explorer serves humans and fee data, not wallet synchronisation.

7. Scope: all views and features of a modern mempool explorer (the mempool.space feature set, section 5.3), cut to Elektron Net (section 5.4). Features that do not exist on this chain (Lightning, Liquid, accelerations, Bitcoin-only mining pool data) are not built.
8. Design: the Photon look (dark, terminal typography, the existing themes) in a **flat** layout: one column of plain sections, no panes inside panes, no maximize or depth effects. Mobile and desktop browsers are equal targets (section 5.1). This is a new design for the explorer views only; the pool views keep their pane layout.
9. History is stored: block summaries (key figures per block, no raw block archive) are kept in SQLite beyond the pruning window, backfilled from the retained window at the first start (section 3.4).
10. Address and transaction lookup use an own index inside `photond`, limited to the retained window (section 8). No `electrs`, no `-txindex` (the node forbids it).
11. Broadcast of transactions (`sendrawtransaction`) is available behind `explorer.broadcast = true`, default off, with its own rate limit.
12. Fiat prices are optional (`explorer.price_sources`, default empty): without a source there are no external requests and no price display.

Non-goals: a port of the mempool.space backend code, Lightning and Liquid views, accelerations, any dependency on Electrum or `electrs`.

## 2. Verified facts and constraints

These were read from the repositories and MUST be re-checked against the pinned node commit before implementation.

1. **Pruning.** Every Elektron Net node is pruned to 197,280 blocks (about 137 days at 60 s) and no archival mode exists. `getblock` for older blocks fails. Block and transaction pages are therefore limited to the retention window, and the UI MUST say so instead of showing a generic error.
2. **Existing RPC wrapper.** `src/rpc.rs` (`NodeRpc`) speaks JSON-RPC to the node with cookie or password login. Phase 1 builds a second `NodeRpc` for the explorer from the same `[node]` settings: own connection, own credentials refresh, no shared state with the pool.
3. **Existing tip watch.** `Pool::run_tip_loop` polls the tip every `node.poll_ms` and builds epochs (`src/pool.rs`). It is coupled to the pool's candidate building, so the explorer polls the tip by itself (`explorer.poll_ms`, default 1000, one cheap `getbestblockhash`) instead of subscribing. Sharing the pool's tip event is possible later; isolation came first.
4. **Existing snapshot.** `template.rs` already parses `getblocktemplate` into `Gbt` and `TxSet` (txids, fee per transaction). This is the data the projected blocks view needs, so the pool and the explorer read one copy.
5. **Route collision.** The admin API already owns `/api/v1/blocks`, `/api/v1/summary` and others (operator listener only). The mempool.space API uses `/api/v1/blocks` for chain blocks. The two MUST NOT share a path on one listener (section 4).
6. **Static routes.** `src/public.rs` lists every served file and page route explicitly. New pages and scripts MUST be added there.
7. **UI shell.** `ui/spa.js` swaps views in place (`routeOf`, `Views[name].mount/unmount`), the title bar in `ui/index.html` holds the navigation, scripts are plain files without a build step. The explorer UI follows the same rules.
8. **Explorer link today.** `api.explorer_url` and the installer variable `EXPLORER_URL` point to an external explorer, and the payout fee estimate can ask `<explorer_url>/api/v1/fees/recommended`. `elektron-net-mobile` also takes fee estimates (fallback behind its own node) and transaction links from an editable explorer list, default `https://mempool.elektron-net.org`. The compatibility subset of section 4.2 therefore keeps the mobile wallet working when the public explorer moves to `photond`.
9. **License.** `elektron-net-mempool` is AGPL-3.0. Reading its API for compatibility is fine. Copying its code or its Angular frontend into `photond` is not, unless the licensing of `photond` is decided first (open question 1).

## 3. Architecture

```
                    +--------------------------- photond ----------------------------+
 elektrond  <-RPC-> | pool.rs, rpc.rs (pool: tip loop, candidates, payouts)            |
 (read-only         |                                                                  |
  for mempool       |   chain/ (new, own NodeRpc, own tip and mempool poll)            |
  mode)             |         snapshot (Arc, swapped as a whole), fee histogram, fees  |
                    |         later: projector, recent blocks, tx lookup               |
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
| `poller` (phase 1) | Every `explorer.poll_ms`: `getbestblockhash`; on a new tip `getblockchaininfo` and `getblockheader`; `getmempoolinfo` for the totals. At most every `explorer.histogram_secs` and on every new block: `getrawmempool true` for the fee histogram and `estimatesmartfee` (targets 1, 30, 60 and 144 blocks). Phase 2 replaces the full `getrawmempool true` read by a txid diff with bounded fetches, because the full read is expensive for a large mempool. |
| `snapshot` | Immutable `Arc` swapped atomically: tip, mempool counts and vsize, fee histogram, projected blocks. Readers (HTTP, SSE, WebSocket) never take a lock on the pool. |
| `projector` | Builds projected blocks from the snapshot by ancestor-aware fee rate ordering (the algorithm class of `rust/gbt` in `elektron-net-mempool`, implemented independently). Output: up to `chain.projected_blocks` (default 8) blocks of `{fees, vsize, nTx, feeRange, medianFee}`. |
| `fees` (phase 1) | Recommended fee rates (fastest, half hour, hour, economy, minimum) from `estimatesmartfee`; a target the node cannot answer yet falls back to the minimum fee (`estimated: false`). Phase 2 derives them from the projected blocks and keeps `estimatesmartfee` as a cross-check. |
| `recent` | Ring buffer of the last `chain.recent_blocks` (default 30) blocks: height, hash, time, size, weight, nTx, total fees, median fee, miner name from the pool registry when known. Filled at startup from the node, then incrementally. |
| `lookup` | Transaction by txid: mempool first (`getmempoolentry`, `getrawtransaction`), then confirmed within the pruning window if the node can serve it. Block by hash or height within the window. Outside the window: typed "pruned" answer. |

The `getrawtransaction` path for confirmed transactions depends on what the node offers (no `-txindex` on a pruned node, so only transactions of blocks the node can read and a `blockhash` hint). Which lookups work without an index MUST be measured against the node in phase 1 and documented here.

### 3.3 Sharing with the pool

In `both` mode the pool and the explorer run in one process with separate node connections (phase 1). The mempool snapshot used by the pool for candidates (`TxSet`) is the same data as the explorer's projected block 1 plus attestation data that only the pool has; sharing it is a phase 2 topic. The explorer MAY show pool-specific overlays in `both` mode: blocks found by this pool, the pool's current candidate against projected block 1 (fees, nTx), time from tip to first job (`p50`, `p95` from the engine view).

### 3.4 Persistent store (from phase 2a)

One SQLite file (`explorer.db`, `[explorer] db_path`, empty switches the store off) written only by the indexer task (`src/chain/indexer.rs`) and read by the API through the same connection (`src/chain/store.rs`, WAL mode, every call short on a blocking thread). Built so far: `blocks`, `mempool_stats`, `txs`, `outs`, `ins` and `addr_tx`. Also built: `replaced` (transactions the mempool dropped for a replacement, kept 30 days), `pool_attr` (registry attribution, section 3.5) and `stale` (blocks a reorg replaced: hash, height, time, tx count, fees, tag, coinbase address, time of the replacement; filled from `delete_from` before the rows go, kept forever). Content:

| Table | Content | Retention |
|---|---|---|
| `blocks` | per block: height, hash, time, size, weight, tx count, total fees, median fee rate, fee percentiles, subsidy, coinbase text, attestation hash, miner (registry name when known), difficulty, orphan flag | forever (key figures only, about 300 bytes a block, 525,600 blocks a year about 150 MB) |
| `mempool_stats` | one sample per minute: tx count, vsize, total fees | 60 days (planned: incoming rate, fee histogram, hourly samples after that) |
| `txs` | txid to (height, position) of the block it is in, for lookup | retained window only |
| `outs`, `ins` and `addr_tx` | per output (txid, n, address, value), per input (spent txid and n, spending txid, address and value from the prevout) and per address and transaction (position, net change); unspent outputs are the `outs` rows without an `ins` row (section 8) | retained window only |
| `replaced` | RBF replacements seen in the mempool (replaced txid, replacing txid, time, both fees and sizes, whether the old one signalled) | 30 days |
| `pool_attr` | block hash to pool name, written only after the pool confirmed the block (section 3.5); kept by hash, so a reorg never moves a name to another block | forever |

Backfill: at the first start the explorer stores the tip, then follows new blocks at once and reads the retained window back block by block (`getblock` verbosity 3, which includes prevouts for unpruned blocks), newest block first, at `backfill_blocks_per_min` (default 600) so the node and the pool are not disturbed. `/explorer/v1/info` and the address page show the progress ("indexing: 63 percent, history from block X"). A block the node reports as pruned ends the backfill. Blocks older than the window can never be backfilled; their rows exist only from the day the explorer ran. A reorg is found by comparing the stored hash of the newest block with the node's, the rows from that height up are removed and the new blocks follow. When the node prunes a block its `txs`, `outs`, `ins` and `addr_tx` rows are deleted, the `blocks` row stays, so a pruned block page still shows the key figures (size, weight, fees, fee rates, miner tag, PQ counts) from the history.

Mempool-side state (not persisted): the set of mempool transactions with fee, vsize, ancestors and first-seen time, kept in memory to build projected blocks, RBF replacements and CPFP packages. It is rebuilt from the node at startup.

### 3.5 Pool names from the registry

`src/chain/pools.rs` follows the integration guide of the registry (`elektron-net-registry`, `doc-elektron/integration-mempools.md`). `pools.txt` of `[registry] url` (default the shared registry) is fetched every 15 minutes with three quoted fields per line (type, name, url); the last good file is cached next to the store (`pools-registry.txt`) and read first at startup, and an empty or unparsable answer never replaces a good list. A report is resolved only through this list, never through a url the caller sends. The name is stored per block hash in `pool_attr`, is loaded into memory at startup and shows on the strip tiles, the block page (REGISTRY badge), `/explorer/v1/blocks` and the miner ranking of the mining page. `[explorer] pool_names = false` switches it off; it needs the store. A pool listed in `mempools.txt` as well needs no special case: the pool side (`src/registry.rs`) and the explorer side are independent.

## 4. API

### 4.1 Native API (v1, read-only)

Namespace `/explorer/v1/`, JSON, mounted on the public listener and on the operator listener. Rate limit and `trust_proxy` of the public listener apply (`[public] rate_per_min`).

| Endpoint | Content |
|---|---|
| `GET /explorer/v1/info` | `{modules: ["pool","explorer"], network, tip{height,hash,time}, pruneDepth, retentionFromHeight}` for the UI to decide which views to offer |
| `GET /explorer/v1/mempool` | `{count, vsize, totalFees, histogram[]}` |
| `GET /explorer/v1/mempool/blocks` | projected blocks |
| `GET /explorer/v1/mempool/blocks/:n` | the transactions of projected block `n` as `[txid, weight, fee]` by fee rate (at most 3,000, the heaviest if more) for the treemap |
| `GET /explorer/v1/fees` | recommended fee rates |
| `GET /explorer/v1/blocks?start=h&limit=n` | recent blocks (clamped to the retention window) |
| `GET /explorer/v1/block/:hash` and `/block-height/:h` | block header data and txids (paged) |
| `GET /explorer/v1/tx/:txid` | transaction detail, status `mempool`, `confirmed`, or `pruned`; a confirmed transaction in the index is found without a block hint |
| `GET /explorer/v1/address/:addr` | `{address, balance, received, spent, nTx, nUtxo, index{from,to,target,tip,percent,complete}}` within the indexed window; 400 for a bad address or when the index is off |
| `GET /explorer/v1/address/:addr` (field `pending`) | `{count, delta, txs[{txid,delta,fee,vsize,rate,time,rbf}] (newest 25), tracked, total, complete}`: unconfirmed transactions that pay to or spend from the address, from the mempool table of `src/chain/pending.rs` (new transactions are read once with `getrawtransaction` verbosity 2 and `getmempoolentry`, at most 30 per 2 s; mined or dropped ones leave; above 50,000 mempool transactions nothing is tracked and `complete` is false). `delta` counts only inputs whose prevout the node reports |
| `GET /explorer/v1/address/:addr/txs?after=height:pos` | history, newest first, 25 per page: `{txs[{txid,height,pos,time,delta}], more}` |
| `GET /explorer/v1/address/:addr/utxos` | unspent outputs (at most 100) |
| `GET /explorer/v1/graphs?range=6h\|1d\|7d\|30d\|all` | per bucket (about 120, at least 60 s wide) from the block history: `{t, n, difficulty, weight, fees, txs, size, pqOutputs, pqSpends, first, last}`; the client derives hash rate (difficulty times 2^32 over the block interval), interval and fill |
| `GET /explorer/v1/graphs/mempool?range=` | the minute samples of the mempool per bucket: `{t, count, vsize, fees, peak}` |
| `GET /explorer/v1/mining?range=1d\|7d\|30d\|all` | `{total{blocks,first,last,difficulty,fees}, miners[{key,kind,blocks,fees,subsidy,lastHeight,address}]}`; a miner is the registry pool name when the block is attributed (`kind` `pool`), else the coinbase text (`tag`), else the address of the largest coinbase output (`address`) |
| `GET /explorer/v1/difficulty` | `{difficulty, epoch{startHeight,startTime,blocksIn,blocksTotal,progress,changePct,estTime,remainingBlocks,blockTime,targetBlockTime}, halving{subsidy,nextSubsidy,nextHeight,remainingBlocks,estTime,era,interval,issued,maxSupply,schedule[{era,height,subsidy,estTime}] (next 6)}}`; `issued` is the subsidy schedule up to the tip (no fees, no lost coins) |
| `GET /explorer/v1/difficulty/history` | the first block of each epoch in the history, newest first (at most 60): `[{height,time,difficulty,changePct,epochSecs}]`; the change is only given when the epoch before is stored too |
| `GET /explorer/v1/rbf` | the newest 100 replaced transactions: `[{txid, by, time, fee, vsize, byFee, byVsize, signalled}]`; `signalled` false means replaced under full RBF. A replaced txid in `tx/:txid` answers `{txid, replaced{...}}`, a transaction that replaced others carries `replaces[]`. Detection (`pending.rs`): a transaction that leaves the mempool, is not in the newest 3 blocks and whose inputs another mempool transaction now spends (waits up to 90 s for that transaction) is replaced; the rows are kept 30 days in `replaced` |
| `GET /explorer/v1/chaintips` | `{tips[{hash,height,branchLen,forkHeight,status,time,nTx}], stale[{hash,height,time,nTx,totalFees,tag,address,replacedAt}]}`: the branches next to the active chain (`getchaintips`, at most 12) and the replaced blocks of the history (at most 50) |
| `POST /api/v1/pool-registry/report` | body `{name, blockHash}` as in the registry protocol: 400 bad payload, 404 name not in the synced `pools.txt`, 503 pool names off, else `{attributed}`. The explorer calls `<registered url>/api/pool/identity/confirm?blockHash=` (5 s) and attributes only on `confirmed: true`; a block the node does not know yet is retried every 10 s for 30 minutes. Rate limited like the rest of the API |
| `GET /explorer/v1/address/:addr/check` | compares the indexed balance with the node's UTXO set (`scantxoutset`): `{verdict: match \| older \| mismatch \| indexing \| behind, node{balance,nUtxo,height}, index{balance,nUtxo,from,to}, difference}`; scans run one at a time with a 2 s pause, results are cached for 60 s, a scan is cut off after 300 s |
| `GET /explorer/v1/events` | Server-Sent Events: `tip`, `mempool` (count, vsize, fee summary), `blocks` (projected blocks changed) |

SSE is used instead of WebSocket, because the pool UI already uses it (`/public/v1/events`) and it needs no extra dependency.

Planned endpoints (phases 2 to 4), all `GET` unless noted, paged lists use `?after=` cursors:

| Endpoint | Content |
|---|---|
| `/explorer/v1/mempool/recent` | latest transactions entering the mempool |
| `/explorer/v1/blocks`, `/block/:hash`, `/block-height/:h`, `/block/:hash/txs`, `/block/:hash/audit`, `/block/:hash/attestation` | recent blocks, one block, its transactions, expected versus actual content, its UTXO attestation |
| `/explorer/v1/tx/:txid`, `/tx/:txid/status`, `/tx/:txid/cpfp`, `/tx/:txid/rbf`, `/tx/:txid/raw` | transaction with prevouts, confirmation state, CPFP package, replacement history, hex |
| `/explorer/v1/address/:addr`, `/address/:addr/txs`, `/address/:addr/utxos` | balance and history within the retained window |
| `/explorer/v1/search?q=` | resolves a txid, block hash, height or address to a page |
| `/explorer/v1/difficulty` | current epoch progress, estimated change and date, previous adjustments |
| `/explorer/v1/chain` | supply (`gettxoutsetinfo`), subsidy, halving countdown, checkpoint snapshots |
| `/explorer/v1/mining/pools`, `/mining/pool/:id`, `/mining/hashrate` | pool ranking and pages, hashrate and difficulty series |
| `/explorer/v1/graphs/:name?range=` | series for every graph (section 5.3) |
| `/explorer/v1/rbf`, `/rbf/recent` | replaced transaction trees |
| `POST /explorer/v1/tx` | broadcast, only with `explorer.broadcast = true` |
| `/explorer/v1/status` | indexing progress, node link, versions, store size |

### 4.2 Compatibility subset (optional)

With `[explorer] compat_api = true`, the **public listener only** also serves a subset under mempool.space paths: `/api/v1/fees/precise`, `/api/v1/fees/recommended` (both are called by `elektron-net-mobile`, `ExplorerClient.kt`), `/api/mempool`, `/api/v1/fees/mempool-blocks`, `/api/blocks`, `/api/block/:hash`, `/api/tx/:txid`. Purpose: existing links and the payout fee estimate keep working with `explorer_url` pointing at the pool itself. The operator listener never serves the compatibility paths, so `/api/v1/blocks` of the admin API is not shadowed.

### 4.3 Static routes

The page paths of section 5.2 and the scripts of the explorer views are added to the explicit list in `src/public.rs` (and the operator listener's shell routes in `src/api.rs`) as the pages are built. Anything not on the list stays 404.

## 5. Web UI

### 5.1 Design

- **Look:** the Photon look of the existing pages: dark background, monospace for data, the theme system (`THEMES` in `common.js`, remembered in `localStorage`), accent colors from CSS variables. The music player stays in the title bar.
- **Flat:** every page is a single column of plain sections separated by headings and thin lines. No panes inside panes, no maximize, no 3D depth. A section never contains another framed box. Some nested views are allowed where a page needs them (for example a transaction with its inputs and outputs), but nesting stays the exception. Tables are rows, not nested cards.
- **Responsive:** one layout from 320 px to ultrawide. Below 720 px sections stack, tables turn into labelled cards that keep every column (a phone shows the same information as a desktop, nothing is dropped), the title bar becomes a menu button, the block strips scroll horizontally with touch. From 1100 px the dashboard uses two columns. Tap targets are at least 44 px. Text sizes use `rem`, no fixed pixel widths for content. Tested at 360, 768, 1280 and 1920 px (section 10).
- **Fast and light:** plain JS files, no build step, no framework, no external requests. Charts and block graphics are SVG or canvas drawn by `charts.js` and `blocks.js`. A page works with scripts of at most a few hundred KB in total.
- **Accessible:** keyboard reachable menu and search, visible focus, `prefers-reduced-motion` stops animations, colors keep AA contrast in every theme, every graphic has a text equivalent (table or list).
- **Real URLs:** every page has its own path and works as a deep link and with the browser back button (History API in `spa.js`). The server answers all view paths with the shell (explicit list in `src/public.rs`).
- **Units and format:** ELEK with the choice ELEK, mELEK, bit, lepton (as in `elektron-net-mobile`), thousands separator and UTC or local time switchable, addresses `be1...`.

- **Graphs:** drawn on a canvas by `graphs.js` in the theme colors (glowing line, area, grid, time axis, hover value), with the data table under every graph as text equivalent. The history comes from the store, so a graph covers the time the explorer has run plus the blocks it read back; the hash rate is an estimate from the difficulty and the measured block interval.
- **TRON look:** the explorer pages sit on a light grid floor (perspective grid that scrolls slowly toward the viewer), the blocks strip has a light trail with a light cycle running along it behind the tiles, every box has corner brackets in the two theme colors (`--c1` top left, `--c2` bottom right) and a neon rule under its heading, the tip carries a turning dashed identity disc, projected blocks are swept by a scan line and treemap cells get a bright wire edge. All of it is CSS on the theme variables, so every theme recolors it. `prefers-reduced-motion` stops all animation.
- **Cockpit:** from 900 px the dashboard fits one screen without page scrolling: search, status strip, blocks strip, then three panes side by side (mempool with fee histogram, the projected block as a treemap, network with the tabs fees, difficulty, halving and chain). A pane that holds more than fits scrolls inside itself. Below 900 px one pane is shown at a time, chosen by the tabs MEMPOOL, BLOCK and INFO. The latest blocks have their own page `/blocks`, so the dashboard carries no long table.
- **Treemap:** a projected block is drawn on a canvas (`treemap.js`) as a squarified treemap: the area is the weight, the color the fee rate (same hue scale as the tiles) and a solid gold fill marks transactions of 8,000 WU or more, which is the size class of a post-quantum payment (about 8,500 WU). Hover or tap shows the transaction; `/mempool-block/:n` draws the same treemap large with the 50 highest fee rates below it.
- **Languages:** the UI translates at runtime (`i18n.js`). The English text is the key, `T('text {n}', {n})` interpolates, a missing entry falls back to English. A language is one file `ui/lang/<code>.js` calling `I18n.add(code, name, map)` and one `ASSETS` entry; the selector in the title bar appears as soon as more than English is loaded, the choice is kept in `localStorage`, the first visit follows the browser language. Shipped: English, German, Turkish, Spanish, French, Italian, Portuguese, Dutch, Polish, Russian, Swedish, Greek (each with all 369 texts; a new file must carry the same keys as `de.js`, placeholders such as `{n}` unchanged). The 39 locales of the `elektron-net-mempool` fork (Angular `.xlf`) can seed the shared terms later.
- **Blocks strip:** the dashboard opens with a cyberpunk strip: projected blocks on the left (the next block closest to the tip), a glowing tip column in the middle with the height and a ring for the time since the last block, confirmed blocks on the right. Each block is a tile with angled corners and a tank whose segmented fill level shows the weight against the block limit. The neon hue follows the median fee rate (cyan for cheap, violet and magenta, red for expensive). The difficulty epoch and the halving show as segmented progress meters. Values reach the DOM through data attributes and the CSSOM because the CSP forbids style attributes.

Motion: a found block slides in with a glitch and a flash (`.tile.arrive`, `.tipcol.hit`, started at the elapsed time through the CSSOM variable `--d` because the strip re-renders), and `treemap.js` animates the difference between two drawings of the projected block (new cells glow in, kept cells glide, gone cells dissolve, one scan line). Everything is off under `prefers-reduced-motion`.

### 5.2 Navigation and routes

Title bar: logo and name, the two main entries MEMPOOL (where the explorer runs) and MINING POOL (where the pool runs), language, music player, clock. Under the bar a section row lists the items of the active entry: MEMPOOL has DASHBOARD, BLOCKS, NEXT BLOCK, MINING and GRAPHS (later TOOLS), MINING POOL has POOL, ENGINE, MINER and OPS (operator listener only). The row scrolls sideways on a phone, so the same items stay reachable there. Block, transaction and address pages keep MEMPOOL highlighted.

| Path | Page |
|---|---|
| `/` | Dashboard |
| `/blocks`, `/block/:id` | block list, block page (id is hash or height) |
| `/tx/:txid` | transaction |
| `/address/:addr` | address: balance, history, unspent outputs, indexing notice |
| `/difficulty` | difficulty and halving: adjustment progress and forecast, block time of the epoch, halving countdown, supply, difficulty chart and adjustment history, next halvings |
| `/mining` | mining page: hash rate, difficulty, blocks, interval, hash rate graph and the miner ranking for 1d, 7d, 30d or all (later `/mining/pool/:id` with the registry) |
| `/graphs` | ten graphs with a range switch (6h, 1d, 7d, 30d, all): hash rate, difficulty, block interval, block fill, fees and transactions per block, PQ spends, pending transactions, mempool size, pending fees; each has a data table twin (later `/graphs/:name`) |
| `/mempool-block/:index` | one projected block (the path mempool.space uses) |
| `/rbf` | replacements |
| `/difficulty` | difficulty and halving |
| `/tools/broadcast`, `/tools/calculator`, `/tools/clock` | broadcast (if enabled), fee and unit calculator, block clock |
| `/docs/api`, `/about`, `/status` | API documentation, about, status |
| `/pool`, `/engine`, `/miner`, `/ops` | the mining pool views (only with the pool module) |

### 5.3 Pages and features (mempool.space feature set)

Each item is built natively against the node and the store. Phase in brackets, see section 9.

**Dashboard `/`** (2a)
1. Blocks strip: projected blocks on the left (fee range, median fee, vsize fill, tx count, time until the likely confirmation), a divider with the chain tip, and confirmed blocks to the right (height, median fee, size, tx count, pool, age). Horizontally scrollable, newest block animates in. Tapping a block opens it.
2. Fee box: next block, 30 minutes, 1 hour, economy, minimum, in lepton per vbyte.
3. Difficulty and halving box: epoch progress bar (blocks of 2016), estimated change and date, blocks and time to the next halving, current subsidy.
4. Mempool box: pending count, size, total fees, incoming rate, with a sparkline.
5. Mempool graph: size by fee band over the last hour to 3 days, incoming transactions rate.
6. Recent transactions: live list of transactions entering the mempool (txid, value, size, fee rate).
7. Recent blocks table: latest blocks with pool, fees, size, tx count.
8. In `both` mode a pool strip: blocks found by this pool, hashrate, link to the pool page.

**Block page** (2a, 2c)
Header data (height, hash, time, size, weight, tx count, difficulty, nonce, version, merkle root, previous and next block), reward split into subsidy and fees, miner and pool, fee distribution, a block overview graphic of all transactions by fee rate and size, paged transaction list with fees, size and in and out amounts, and for Elektron the **attestation panel** (coinbase decode with the two OP_RETURN outputs, UTXO attestation hash, optional third pool message, validity as the node checked it, checkpoint snapshot marker when the block is a checkpoint). Audit (2c): which transactions the projected block expected versus what was mined, health score, missing and added transactions.

**Transaction page** (2a, 2c)
Status (mempool with position in the projected blocks and estimated time, confirmed with confirmations, replaced, pruned), fee, fee rate with a rating against the current estimates, size, weight, inputs and outputs with addresses, amounts, script types and the flow diagram, prevout data inside the window, RBF flag and replacement history, CPFP ancestors and descendants with the package fee rate, locktime, hex, features (SegWit, Taproot, RBF, OP_RETURN text decoded). For old transactions outside the window: a clear notice with the block they were in, if known from the store.

**Address page** (2c): balance, received and spent within the window, unspent outputs, paged history with running balance, mempool transactions first, QR code of the address, a notice about the window.

**Search** (2a): txid, block hash, height, address, pool name. Resolves through `/explorer/v1/search`, jumps directly when unique, shows suggestions otherwise.

**Mining** (2b): pool ranking by blocks and hashrate over 24 h, 3 d, 1 w, 1 m and all, pool page (blocks found, share, hashrate, links), hashrate and difficulty chart, block rewards, unknown-pool bucket, the Elektron registry as the source of pool identity (`guideline-pool-registry-reporting.md`).

**Graphs** (2b): mempool size, incoming transactions, fees per block, block fee rates, block fees versus subsidy, block rewards, block sizes and weights, block health, hashrate, difficulty adjustments, supply, transactions per day, UTXO set size at the checkpoints. Ranges 1 h to all stored history.

**More** (2c, 2d): replaced transactions (`/rbf`), stale blocks and chain tips, difficulty page with the adjustment history, halving and supply page, block clock, fee and unit calculator, broadcast (optional), API documentation (generated from the real routes), status page (node link, version, indexing progress, store size, uptime), about page, optional fiat price (section 1, decision 12).

### 5.4 Elektron Net specifics

- **Time scale:** blocks every 60 s, so the projected blocks strip shows time in minutes, the confirmation estimates are minutes, and the default graph ranges are chosen for a 1,440 blocks per day chain.
- **Networks:** `[pool] network` accepts mainnet, testnet, testnet4 and regtest, and the explorer follows the node on that network. The prune depth is taken per network from the node's chainparams (mainnet and testnet4 197,280, testnet 300, regtest 100). Test networks allow minimum difficulty blocks, so the difficulty forecast carries a warning there.
- **Pruning:** every page that needs old data shows the retained window and the store's own history start. Outside both, the page says "pruned" with the reason instead of an error.
- **Attestation:** each block carries the UTXO set commitment (MuHash from height 137,000). The explorer shows it, and checkpoint snapshots (every 197,280 blocks) are marked.
- **Post-quantum (EIP-2 DOA-PQ):** a PQ output is witness version 2 with a 40-byte program (script `5228` plus 80 hex characters, reported by the node as `witness_unknown`). A spend counts as PQ when the output it spends has such a script (what the consensus rules look at), or, where the node gives no prevout, when its witness has exactly the shape of an SLH-DSA-SHA2-128s spend: two items of 7,856 B (signature) and 32 B (public key). The transaction page says which of the two recognized it (`pqBy`: `script` or `signature`); the shape is a heuristic and the script stays the reference. The explorer marks PQ outputs and spends with a gold PQ badge (`--pq`, apart from the fee rate hues), shows the witness item sizes and sums the PQ outputs, spends and witness bytes per transaction and per block. Blocks with PQ activity get a gold frame and a chip with the count on the blocks strip (`/explorer/v1/pq/blocks`, from the store), and the treemap outlines transactions of 8,000 WU or more in gold. Mempool transactions are marked by size only, because `getrawmempool` carries no witness data. Big witnesses are shown folded. Before activation (`[explorer] pq_activation_height`, default -1 = not scheduled, confirmation depth 6) a PQ spend is flagged `pq-spend-before-activation` because the node policy refuses it in the mempool; a miner can still mine it. After activation the flag is not set. `/explorer/v1/info` reports `pq: {activationHeight, confirmations, active}`.
- **Chain facts:** halving every 2,102,400 blocks, difficulty epoch 2016 blocks (1.4 days), address prefix `be`, units ELEK and lepton, coin type 1370 for wallet links.
- **Ecosystem links:** `elektron-net-mobile` (explorer links and fee fallback, section 4.2), the pool registry, the Photon pool in `both` mode, the faucet where it exists.

### 5.5 Rules

- No build step and no runtime dependencies, as today. The explorer views are plain JS files (`explorer.js` shell and per-page modules) in the existing `Views[name]` contract.
- Live data through one SSE connection per page, closed on `unmount`. Lists and graphs load their data lazily when scrolled into view.
- The UI sends no state-changing requests except the optional broadcast form.
- Large lists are paged by cursor, never loaded whole.

## 6. Isolation requirements

The pool is the money path. The explorer module MUST NOT endanger it.

1. Own tokio tasks with bounded queues and bounded memory. A slow HTTP client MUST NOT block the snapshot update.
2. Readers use the swapped `Arc` snapshot only. No lock shared with Stratum, share accounting or payouts.
3. Node RPC from the explorer goes through a limiter (`explorer.rpc_max_concurrent`, default 2). The rule that the explorer pauses in the first 500 ms after a tip change (pool jobs have priority, see the `tip>job` latency in `guideline-photon-architecture.md`) is NOT implemented in phase 1; the load test of section 10 decides whether it is needed.
4. Expensive lookups (`getblock` verbosity 2, full transaction decode) are cached with a size bound and rate limited per client address.
5. A panic in an explorer task MUST NOT stop `photond` (the release profile keeps `panic = unwind`). The explorer task supervisor restarts the module and logs it.
6. `explorer.enabled = false` removes the module completely, including its routes and scripts. In `pool` mode there is no behavioural change.
7. If load tests (`src/bin/loadtest.rs`) show interference, the explorer is started as its own process (`photon-explorer`, workspace split) from the same sources, behind the same Caddy.

## 7. Configuration and installer

### 7.1 `photond.toml`

```toml
[service]
# Options: "pool" | "mempool" | "both". Default "pool".
mode = "pool"

[explorer]
# Default: true for "mempool" and "both", false for "pool" (not set in the example file).
# enabled = true
# Options: milliseconds >= 200. Default 1000.
poll_ms = 1000
# Options: seconds >= 1. Default 10.
histogram_secs = 10
# Options: whole number >= 1. Default 2.
rpc_max_concurrent = 2
# Options: a file path, "" = no store. Default "explorer.db".
db_path = "explorer.db"
# Options: true or false. Default true.
index_addresses = true
# Options: whole number >= 1. Default 600.
backfill_blocks_per_min = 600
# Options: true or false. Default true. Names the pools of the registry on their blocks (needs the store).
pool_names = true
# Options: block height, -1 = not scheduled. Default -1. The height at which witness v2 spends become standard.
pq_activation_height = -1
```

Planned for later phases, added when the feature exists: `recent_blocks` (default 30), `broadcast` (default false) and `broadcast_rate_per_min`, `price_sources` (default empty), `compat_api` (default false).

Validation at startup: `mode = "mempool"` reads only `[node]`, `[pool] network`, `[public]`, `[api] ui_dir` and `[explorer]`; it needs no payout addresses and no wallet, ignores `[api] listen` (no operator listener) and starts the public listener whatever `[public] enabled` says. `mode = "mempool"` with `explorer.enabled = false` is refused. `mode = "pool"` ignores `[explorer]` unless `enabled = true`. `mode = "both"` requires everything `pool` requires. `api.explorer_url` stays supported for external explorers.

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
| `docker-compose.yml` | node, photond, caddy (the Stratum port is still listed in mempool mode, nothing listens behind it) | node, photond, caddy | node, photond, caddy |
| `EXPLORER_URL` default | external | external until the explorer serves block and transaction pages (phase 2), then own origin | same |
| `CREDENTIALS.txt` summary | pool | URLs only | all |

The compose file keeps the same three services in every mode, so a later switch of `SERVICE` and a re-run of `./install.sh` is an update, not a reinstall. Switching from `mempool` to `pool` or `both` runs the wallet provisioning at that point. Switching to `mempool` MUST NOT delete the wallet or the ledger and MUST warn that payouts stop.

## 8. Address and transaction index

Decided: an own index inside `photond`, no `electrs`, no `-txindex` (the node does not allow it). While indexing each block of the retained window the explorer stores, in SQLite (section 3.4): txid to (height, position); for every output script hash the funding transaction and the output index; for every input the spent output (taken from the prevout data of `getblock` verbosity 3). From these the address page computes balance, received, spent, unspent outputs and the paged history, and the transaction page shows prevouts.

Limits and consequences:

1. History older than the retained window does not exist on the node and cannot be indexed. The address page states the window and, if the explorer started later than the window begins, the earliest height it knows.
2. The index grows with the number of transactions in the window and is pruned along the window (rows older than `retentionFromHeight` are deleted block by block). The status page shows its size.
3. Balance correctness: the balance is the sum of the indexed outputs without a spend, so it counts outputs created inside the window; an output older than the window that is still unspent is not seen. The address page has a CHECK button that asks the node for the real figure with `scantxoutset` (`/address/:addr/check`) and says whether they agree. A node figure above the index (`older`) is normal for old outputs, a node figure below it (`mismatch`) means the index missed a spend and is shown as an error; the check is never run on its own. Unconfirmed transactions of an address are not shown yet.
4. Reorgs roll the index back with the block rows (section 3.4).
5. Privacy: the explorer stores only public chain data. No request logs with addresses are kept.

### 8.1 Broadcast

`POST /explorer/v1/tx` takes a signed transaction as hex (plain body or `{"hex": ...}`, at most 400,000 hex characters) and hands it to the node with `sendrawtransaction`. The node decides with its own relay policy; its error code and message come back as a 400. `[explorer] broadcast = false` switches the endpoint and the page `/broadcast` off (`/explorer/v1/info` carries `broadcast`). The endpoint sits under the same per-IP rate limit as the rest of `/explorer/v1/`. Nothing about the transaction is stored by the explorer beyond what the mempool tracking already records.

### 8.2 Fiat display

`[explorer] fiat_currency` plus either `fiat_rate` (fixed price of one ELEK) or `fiat_url` and `fiat_path` (a JSON document and the dotted path to the number, strings with a number count) switch the fiat display on. The url is read every `fiat_refresh_secs` (at least 60) with a 10 second timeout and a 1 MiB cap; a value that is not finite, not positive or above 1e12 is refused. A rate from the url older than 6 hours is dropped, a fixed rate is then used again if one is set. `GET /explorer/v1/fiat` answers `{currency, rate, time}` (`time` 0 for a fixed rate) or `null`. The UI offers the currency as a third unit; amounts are converted in the browser (`amt()` in `ui/common.js`), nothing is stored or sent to the node. The price is the operator's statement, not a market feed that the explorer vouches for.

### 8.3 mempool.space compatible API

`src/chain/compat.rs` maps the explorer views to the shapes of the mempool.space REST API, so existing wallets, scripts and monitoring work unchanged. Served paths (GET unless noted): `/api/v1/fees/recommended`, `/api/v1/fees/mempool-blocks`, `/api/v1/difficulty-adjustment`, `/api/mempool`, `/api/blocks/tip/height`, `/api/blocks/tip/hash`, `/api/block-height/:h` (text), `/api/block/:hash`, `/api/block/:hash/status`, `/api/blocks[/:startHeight]` and `/api/v1/blocks[/:startHeight]` (10 blocks), `/api/tx/:txid` (`?block=<hash>` helps to find a confirmed transaction), `/api/tx/:txid/status`, `/api/tx/:txid/hex` (text), `POST /api/tx` (raw hex in, txid text out, 400 with the node's reason), `/api/address/:addr` and `/api/address/:addr/txs` (25 per call, `?after_txid=`).

More paths: `/api/v1/fees/precise`, `/api/v1/fees/target/:n` (not part of mempool.space: the fee rate to be confirmed within n blocks, from the projected blocks and the node estimate), `/api/mempool/txids`, `/api/mempool/recent`, `/api/block/:hash/{txids,txs[/:start],raw}`, `/api/tx/:txid/{raw,outspends,outspend/:vout}`, `/api/v1/cpfp/:txid`, `/api/address/:addr/{utxo,txs/chain[/:last],txs/mempool}`, `/api/v1/validate-address/:addr`, `/api/v1/mining/pools[/:period]`, `/api/v1/mining/hashrate/:period`, `/api/v1/mining/difficulty-adjustments`, `/api/v1/replacements`, `/api/v1/prices`, `/api/v1/historical-price` and the WebSocket `/api/v1/ws` (`{"action":"want","data":["blocks","stats","mempool-blocks"]}`, answers `blocks`, `block`, `mempoolInfo`, `fees`, `da`, `mempool-blocks`).

Differences a client must know: amounts are leptons and fee rates lepton per virtual byte; `mempool_stats` of an address carries the net change of its unconfirmed transactions (counts of outputs are 0); block lists carry only the fields the history keeps (no merkle root, nonce or bits), the single block call has all of them; `extras` holds fees and the pool name where the registry knows it; replaced transactions answer 404; `outspends` tells spent or unspent but not the spending transaction; `mining/pools` ranks pools, coinbase tags and payout addresses; periods map to the history ranges (6h, 1d, 7d, 30d, all); `prices` carries the one configured currency; the WebSocket serves no address or transaction tracking. Not served: Lightning, accelerations, block audit and health, `mining/blocks/fee-rates` (the history keeps no per block percentiles), `address-prefix`. The paths sit under the same request limit as `/explorer/v1/`. `/api-docs` is the page that lists them.

Added later: `/api/block/:hash/header`, `/api/block/:hash/txid/:index`, `/api/v1/block/:hash` (with `extras`: reward, average fee, coinbase address and signature text, pool), `/api/v1/block/:hash/summary` (`flags` is the explorer bit set of section 8.6, not the mempool.space one), `/api/v1/blocks-bulk/:min[/:max]` (100 blocks at most), `/api/tx/:txid/merkle-proof`, `/api/tx/:txid/merkleblock-proof`, `/api/txs/outspends?txids=` (50 at most), `/api/v1/transaction-times`, `/api/v1/tx/:txid/rbf`, `/api/v1/fullrbf/replacements`, `/api/address/:addr/txs/summary`, `/api/v1/mining/reward-stats/:n`, `blocks/timestamp/:ts`, `blocks/fees|rewards|sizes-weights/:period`, `pool/:slug[/blocks[/:height]]` (the slug is the name `mining/pools` lists), `difficulty-adjustments/:interval`, `/api/v1/statistics/:interval` (mempool history) and `/api/v1/backend-info`. Where the history does not hold a figure (`avgHeight`, hash rate of a single pool, USD values) the field is null or 0.

### 8.4 Exports

`src/chain/export.rs` writes CSV (UTF-8, header row, ISO 8601 UTC times): `/explorer/v1/export/graphs.csv?range=`, `mining.csv?range=`, `blocks.csv?from=&count=` (1000 at most, oldest first) and `address/:addr/txs.csv` (5000 rows at most, newest first, from the address index). A text field that starts with `=`, `+`, `-` or `@` gets a leading apostrophe so a spreadsheet does not run it. The pages show a CSV link next to the range selector, on the blocks list and on the address transactions.

### 8.5 Browser notifications

`ui/alerts.js` keeps a watch list (`photon-watch`, 20 entries at most) and an event history (`photon-watch-log`, 50 entries) in `localStorage` and polls `/explorer/v1/tx/:txid` and `/explorer/v1/address/:addr` every 30 seconds while a tab of the site is open. A transaction raises an event when it confirms, reaches 6 confirmations, is replaced or disappears; an address when its transaction count, balance or unconfirmed change differs from the last look. Events appear in the history on `/alerts` and, where the browser permission is granted, as system notifications. There is no server side state, no account and no push service: a closed browser gets no notification. The polling counts against the per-client request limit.

### 8.6 Block map and flow diagram

`/explorer/v1/block/:id/cells` returns the transactions of a block as `[txid, weight, fee, flags, total out]`, heaviest first, 6,000 at most, coinbase left out (`total` tells the real count). `flags` bits: 0 RBF signal, 1 to 2 version (1 to 3, else 0), 3 P2PK, 4 bare multisig, 5 P2PKH, 6 P2SH, 7 P2WPKH, 8 P2WSH, 9 Taproot, 10 OP_RETURN, 11 PQ output or spend, 12 consolidation (3 or more inputs, one output), 13 batch payment (3 or more outputs, at most 2 inputs). The block page draws the cells in the treemap, filters them with Match all, any or none (non matching cells fade) and shows a card on hover. The block strip on that page marks the selected block and loads older blocks on demand. The transaction page draws a flow diagram (`ui/blocks.js` `sankey`) with hover cards and a details view with witness, nSequence and the scripts of inputs and outputs; the server adds `witnessHex` (8 items of 96 bytes at most), `prevScript`, `prevAsm` and `asm` to the transaction JSON for it.

## 9. Phases

Status of 2a: the dashboard with the blocks strip and the projector, the block page, the transaction page, the search, `/blocks`, the SQLite store with the block history and the backfill of the retained window are built. The address index and address page (planned for 2c) are built as well. The theme, amount unit (ELEK or lepton) and time zone (UTC or local) switch is built too (`ui/prefs.js`, kept in localStorage). Of 2b the mining page, the graphs and the history survive-a-restart store are built; the registry names on blocks and in the miner ranking, chain tips and replaced blocks are built; pool pages, the difficulty and halving page and chain tips are open.

| Phase | Content | Exit criterion |
|---|---|---|
| 1 (done) | Installer service modes (`SERVICE`, default `both`), `[service]` and `[explorer]` config, chain module (poller, snapshot, fee histogram, fees), `/explorer/v1/` (`info`, `mempool`, `fees`, `events`), first MEMPOOL view, navigation by service mode. | `mempool` mode runs without wallet and Stratum. `pool` mode unchanged. |
| 2a (first part done) |  New flat design system (CSS, menu, search, theme, units, responsive rules), in-memory mempool model, projector and projected blocks, blocks strip, dashboard (section 5.3), block page, transaction page, search, `/blocks`, SQLite store with block rows and backfill of the retained window, `/explorer/v1/` endpoints for them. | Dashboard, block and transaction pages work on 360 px and 1920 px; projected block 1 matches the node's `getblocktemplate` transaction set approximately on regtest (the projector follows the same ancestor-package ordering, small differences are expected); pool `tip>job` p95 unchanged (section 10). |
| 2b | Mining and pool pages from the registry, difficulty and halving page, graphs (section 5.3) from `blocks` and `mempool_stats`, chain tips and stale blocks. | Every graph has a data table twin and loads from the store; history survives a restart. |
| 2c | Address and transaction index (section 8), address page, CPFP and RBF (mempool tracking, `/rbf`, replacement history), block audit and health, attestation panel details. | Address balances match `scantxoutset` on regtest; replaced transactions are listed with their successors. |
| 2d | Broadcast page (optional), calculator, block clock, status page, API documentation page, optional fiat price, language files, polish (accessibility, performance budget). | Lighthouse accessibility and performance targets of section 10 met. |
| 3 | Compatibility subset (including the endpoints `elektron-net-mobile` uses), explorer URL pointing at the own origin, optional workspace split and separate process. | `explorer_url` pointing at the own origin works for all links and the fee estimate, also in `elektron-net-mobile`. |

## 10. Tests and acceptance

- Unit: projector on fixed mempool fixtures (ordering, ancestor packages, weight limit), fee recommendation from projected blocks, retention window logic, config validation per mode.
- Integration: `test/` scripts in the style of the existing steps. Regtest node with a filled mempool: projected block 1 matches the node's `getblocktemplate` transaction set approximately; a mined block moves the strips.
- Load: run `src/bin/loadtest.rs` with 1,000 simulated miners while 500 explorer clients poll and stream. Pool `tip>job` p50 and p95 MUST stay within 5 percent of the run without the explorer. The explorer clients MUST be rate limited, not the pool.
- Pruning: lookups of a block older than the window return the typed "pruned" answer and the UI shows the notice.
- Installer: dry run of each `SERVICE` value, switch `pool` to `both` and back, check that the wallet and ledger remain.
- UI: browser tests (Playwright) at 360, 768, 1280 and 1920 px for every page and every theme: no horizontal page scroll (except the block strips), no overlapping text, tap targets of 44 px, keyboard navigation reaches search and menu, no console errors, no external requests. Lighthouse targets: accessibility 95 or more, performance 90 or more on the dashboard.
- Store: reorg test (replace the tip block, rows and index follow), restart test (history and indexing state survive), backfill test on a regtest chain with more blocks than the test prune depth.
- Mempool model: RBF and CPFP fixtures, ancestor limits, eviction, node restart.

## 11. Checklist

- [x] `[service]` and `[explorer]` config with validation per mode
- [x] `SERVICE` in `install.sh` and `stack.conf.example`
- [x] `src/chain/` poller, snapshot, fee histogram, fees (phase 1)
- [x] `/explorer/v1/` API (`info`, `mempool`, `fees`, `events`) and SSE, rate limited
- [x] Routes and scripts added to the list in `src/public.rs`
- [x] First MEMPOOL view, navigation and title bar adapt to the service mode, `/pool` route
- [ ] Flat design system, responsive on mobile and desktop (2a)
- [ ] In-memory mempool model, projector, blocks strip, dashboard (2a)
- [ ] SQLite store, backfill, block and transaction pages, search (2a)
- [ ] Mining, pools, difficulty, halving, graphs (2b)
- [ ] Address and transaction index, CPFP, RBF, audit (2c)
- [ ] Broadcast, calculator, clock, status, API docs, fiat option (2d)
- [ ] Isolation requirements of section 6 verified by the load test
- [ ] Compatibility subset on the public listener only, checked against the explorer calls of `elektron-net-mobile` (3)
- [ ] Docs kept in step (`guideline-admin-api-and-ui.md`, `guideline-public-page.md`, `guideline-docker-stack.md`, `README.md`, `CHANGELOG.md`)

## 12. Open Questions

1. License of `photond`: is it kept compatible with the AGPL-3.0 of `elektron-net-mempool` in case logic or assets are taken over, or does the explorer stay a clean-room implementation of the API shape only? (Design and code in this document are written natively, no mempool.space code or Angular assets are used.)
2. Sizing of the transaction and address index for the expected transaction volume of Elektron Net: measure on mainnet data in phase 2a and set the default of `explorer.index_addresses`.
3. Should the compatibility subset (4.2) be enough to retire the separate `elektron-net-mempool` deployment (and with it the `electrs` profile) on the public site, or does it stay in parallel for a transition?
4. One process or workspace with two binaries in the final form (decided by the load test in section 10)?
5. Should mempool-only deployments expose the operator listener at all? (Decided for phase 1: no.)
6. Which price services for the optional fiat display (the list used by `elektron-net-mobile` is the candidate).
