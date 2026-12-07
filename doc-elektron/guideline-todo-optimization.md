# Elektron Net - `elektron-net-photonpool` Optimization To-Do

- **Version:** 0.1
- **Date:** December 7, 2026
- **Audience:** `elektron-net-photonpool` developers, pool operators
- **Status:** open list for the next updates, not scheduled. Pool optimization is second priority for now.
- **Evidence:** `elektron-net` `doc-elektron/benchmark-results-pq-pool-load.md`, section "Complete re-run against the validated node" and the section for `photonpool`. Test: `test/functional/mining_pool_pq_mixed_load.py` (`POOL=photonpool`, `MIX`, `MINERS`, `PROBE_MS`).
- **See also:** `guideline-payout-modes.md`, `guideline-batch-attestation-rpc.md`

---

## Where the pool stands

`photonpool` is the fastest of the three pools. With 1,000 hungry miners at about 8,500 shares per second the new job needs about 0.85 s in PPLNS and PPS mode (0.02 to 0.03 % stale work) and no duplicate share occurred in any run. Memory is 130 to 250 MB at 1,000 miners. The weak spot is the solo mode: one coinbase per miner, so one template per miner. With 1,000 miners and a full PQ block the new job needs up to 2.2 s and stale work is 2.2 to 2.35 %.

## 1. Solo mode job latency (high)

- **Why:** The node builds one coinbase variant and one attestation per miner for every block: 2.2 s until all 1,000 miners hold the new job. At 1,000 miners solo mode shows 0.7 to 2.35 % stale work, PPLNS and PPS 0.00 to 0.03 %. The measurement also shows several template calls per block (5 to 9 at 100 miners) where one would be enough; the reason is not known yet.
- **How:** First find out why a block needs more than one call (batch chunking, retries when the node is busy, or a second request after the tip changed) and remove the extra calls. Then send the job of a chunk to its miners as soon as the chunk arrives instead of waiting for the last one, and put the miners that sent a share most recently into the first chunk.
- **Target:** one batch call per block, half of the miners hold the job after 0.5 s, all after 1.5 s at 1,000 miners.

## 2. Find the limit of share handling (medium)

- **Why:** The tests stop at 8,500 shares per second. The real limit is not known, and CPU (about 3 s for 5 blocks at 1,000 miners) leaves room.
- **How:** Raise the rate (`PROBE_MS` down to 1 to 5 ms, or several simulator processes) until job latency or stale work grows; profile that point (`perf`, per-stage counters) and note which stage limits it.
- **Target:** a documented limit in shares per second per core and the stage that causes it.

## 3. PPS and PPLNS ledger audit (medium)

- **Why:** The ledger keeps one bucket per minute with the sum of the difficulty of the shares. For a bucket with several shares the credit of a single share cannot be recalculated; the test accepts a range for such a bucket. A payout dispute could not be settled share by share.
- **How:** Store the credit (PPS) or the weight (PPLNS) of the bucket beside the difficulty, so that it can be checked against the block subsidy at that height without knowing the split. Keep the bucket size; no per-share row.
- **Target:** the test checks an exact value for every account, not a range.

## 4. Payout ledger at high miner counts (low)

- **Why:** The PPLNS credits of a block cover every miner of the window. The sister pool `ppool` confirmed about 19,000 ledger rows per minute, so the same shape (one row per miner and block) could be a limit here too. `photonpool` was tested with 333 miners per mode, not with a full 1,000 miners in PPLNS.
- **How:** Run PPLNS with 1,000 miners and every miner finding a block; if the ledger lags, insert per block in one transaction and confirm in ranges.
- **Target:** at least 200,000 rows per minute.

## 5. Fresh work for fast miners (low)

- **Why:** The coinbase cannot carry an extranonce because the UTXO attestation commits to the coinbase output (to be confirmed in the code). A very fast miner then depends on version rolling and ntime for new work.
- **How:** Check that jobs with a rolled `ntime` can be sent without a call to the node and that the counter "jobs that repeat earlier work of the same miner" of the simulator stays at 0.
- **Target:** no idle time of a fast miner, no duplicate share.

## How to check each point

`POOL=photonpool MIX=mixed MINERS=1000 PQ_TXS=1000 PROBE_MS=100 ROUNDS=5 SKIP_PAYOUT=1` for the hungry case; record the numbers in the table of `benchmark-results-pq-pool-load.md`. Nothing here changes a consensus rule; the node validates every block of the pool as before.
