//! Recent blocks and the difficulty epoch, read from the node when the tip changes.

use super::{Chain, Tip};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// Blocks per difficulty epoch, seconds between blocks, blocks between halvings (consensus of Elektron Net).
pub const EPOCH_BLOCKS: u32 = 2016;
pub const BLOCK_SPACING: u64 = 60;
pub const HALVING_INTERVAL: u32 = 2_102_400;
/// Subsidy before the first halving in leptons.
pub const INITIAL_SUBSIDY: i64 = 5 * 100_000_000;
/// How many recent blocks the snapshot holds.
pub const RECENT: u32 = 30;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct BlockInfo {
    pub height: u32,
    pub hash: String,
    pub time: u64,
    pub txs: u64,
    pub size: u64,
    pub weight: u64,
    pub fees: i64,
    pub subsidy: i64,
    /// Fee rates in leptons per virtual byte: median, 10th and 90th percentile.
    pub median: f64,
    pub low: f64,
    pub high: f64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Epoch {
    pub start_height: u32,
    pub start_time: u64,
    pub blocks_in: u32,
    /// Expected change of the difficulty at the end of the epoch in percent (positive: harder).
    pub change_pct: f64,
    /// Expected time of the adjustment, Unix seconds.
    pub est_time: u64,
}

pub fn subsidy(height: u32) -> i64 {
    let halvings = height / HALVING_INTERVAL;
    if halvings >= 64 { 0 } else { INITIAL_SUBSIDY >> halvings }
}

/// Leptons issued by the subsidy up to and including `height` (without fees, burned or unspendable outputs).
pub fn issued(height: u32) -> i64 {
    let blocks = height as i64 + 1;
    let (mut left, mut total, mut era) = (blocks, 0i64, 0u32);
    while left > 0 && era < 64 {
        let n = left.min(HALVING_INTERVAL as i64);
        total += n * (INITIAL_SUBSIDY >> era);
        left -= n;
        era += 1;
    }
    total
}

/// Everything the schedule will ever issue.
pub fn max_supply() -> i64 {
    (0..64).map(|e| HALVING_INTERVAL as i64 * (INITIAL_SUBSIDY >> e)).sum()
}

/// Epoch progress for a tip, given the time of the first block of the epoch.
pub fn epoch_for(tip: &Tip, start_time: u64) -> Epoch {
    let start_height = tip.height - tip.height % EPOCH_BLOCKS;
    let blocks_in = tip.height - start_height;
    let elapsed = tip.time.saturating_sub(start_time);
    let remaining = (EPOCH_BLOCKS - blocks_in) as u64;
    if blocks_in == 0 || elapsed == 0 {
        return Epoch { start_height, start_time, blocks_in, change_pct: 0.0, est_time: tip.time + remaining * BLOCK_SPACING };
    }
    let per_block = elapsed as f64 / blocks_in as f64;
    Epoch { start_height, start_time, blocks_in, change_pct: (BLOCK_SPACING as f64 / per_block - 1.0) * 100.0, est_time: tip.time + (remaining as f64 * per_block) as u64 }
}

impl Chain {
    pub(super) async fn block_info(&self, height: u32) -> Result<BlockInfo> {
        let fields = json!(["blockhash", "height", "time", "txs", "total_size", "total_weight", "totalfee", "subsidy", "feerate_percentiles"]);
        let v = self.rpc("getblockstats", json!([height, fields])).await?;
        let p = v["feerate_percentiles"].as_array().cloned().unwrap_or_default();
        let at = |i: usize| p.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        Ok(BlockInfo {
            height,
            hash: v["blockhash"].as_str().ok_or_else(|| anyhow!("no blockhash"))?.to_string(),
            time: v["time"].as_u64().unwrap_or(0),
            txs: v["txs"].as_u64().unwrap_or(0),
            size: v["total_size"].as_u64().unwrap_or(0),
            weight: v["total_weight"].as_u64().unwrap_or(0),
            fees: v["totalfee"].as_i64().unwrap_or(0),
            subsidy: v["subsidy"].as_i64().unwrap_or(0),
            median: at(2),
            low: at(0),
            high: at(4),
        })
    }

    /// The last `RECENT` blocks. Only the blocks that are new (and the last two again, for a reorg) are read; the rest is kept.
    pub(super) async fn recent_blocks(&self, prev: &[BlockInfo], tip: u32) -> Vec<BlockInfo> {
        let oldest = tip.saturating_sub(RECENT - 1);
        let from = prev.last().map_or(oldest, |b| b.height.saturating_sub(2).max(oldest));
        let mut out: Vec<BlockInfo> = prev.iter().filter(|b| b.height < from && b.height >= oldest).cloned().collect();
        for h in from..=tip {
            if let Ok(b) = self.block_info(h).await {
                out.push(b);
            }
        }
        out
    }

    pub(super) async fn epoch(&self, tip: &Tip, prev: &super::blocks::Epoch) -> Result<Epoch> {
        let start_height = tip.height - tip.height % EPOCH_BLOCKS;
        let start_time = if start_height == tip.height {
            tip.time
        } else if prev.start_height == start_height && prev.start_time > 0 {
            prev.start_time
        } else {
            let hash = self.rpc("getblockhash", json!([start_height])).await?;
            self.rpc("getblockheader", json!([hash])).await?["time"].as_u64().ok_or_else(|| anyhow!("no epoch start time"))?
        };
        Ok(epoch_for(tip, start_time))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn supply_follows_the_halving_schedule() {
        use super::*;
        assert_eq!(issued(0), INITIAL_SUBSIDY);
        assert_eq!(issued(HALVING_INTERVAL - 1), HALVING_INTERVAL as i64 * INITIAL_SUBSIDY);
        assert_eq!(issued(HALVING_INTERVAL), HALVING_INTERVAL as i64 * INITIAL_SUBSIDY + INITIAL_SUBSIDY / 2);
        // the leptons lost to rounding in the later eras stay below one lepton per block of an era
        assert!((2 * HALVING_INTERVAL as i64 * INITIAL_SUBSIDY - max_supply()).abs() < 64 * HALVING_INTERVAL as i64);
    }

    use super::*;

    #[test]
    fn subsidy_halves_every_interval() {
        assert_eq!(subsidy(0), 500_000_000);
        assert_eq!(subsidy(HALVING_INTERVAL - 1), 500_000_000);
        assert_eq!(subsidy(HALVING_INTERVAL), 250_000_000);
        assert_eq!(subsidy(HALVING_INTERVAL * 3), 62_500_000);
        assert_eq!(subsidy(HALVING_INTERVAL * 64), 0);
    }

    #[test]
    fn epoch_progress_and_the_expected_change() {
        // 1008 blocks into the epoch after 1008 minutes: exactly on target
        let tip = Tip { height: 4032 + 1008, hash: String::new(), time: 1_000_000 + 1008 * 60 };
        let e = epoch_for(&tip, 1_000_000);
        assert_eq!((e.start_height, e.blocks_in), (4032, 1008));
        assert!(e.change_pct.abs() < 1e-9);
        assert_eq!(e.est_time, tip.time + 1008 * 60);
        // blocks came twice as fast: difficulty is expected to double
        let fast = epoch_for(&tip, 1_000_000 + 1008 * 30);
        assert!((fast.change_pct - 100.0).abs() < 1e-6);
        assert_eq!(fast.est_time, tip.time + 1008 * 30);
        // the first block of an epoch has no data yet
        let first = epoch_for(&Tip { height: 4032, hash: String::new(), time: 5000 }, 5000);
        assert_eq!((first.blocks_in, first.change_pct, first.est_time), (0, 0.0, 5000 + 2016 * 60));
    }
}
