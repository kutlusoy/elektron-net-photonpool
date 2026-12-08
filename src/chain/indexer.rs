//! Fills the store: follows the tip, reads the retained window back newest first at a limited rate, rolls back reorgs and drops what the node prunes.

use super::detail::{ascii_tag, lep, pq_counts};
use super::store::{BlockRows, Store};
use super::{blocks, Chain, Content};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Which blocks the store holds right now.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct IndexState {
    pub low: Option<u32>,
    pub high: Option<u32>,
    /// First block the node still has.
    pub target: u32,
    pub tip: u32,
}

impl IndexState {
    pub fn complete(&self) -> bool {
        matches!((self.low, self.high), (Some(l), Some(h)) if l <= self.target.max(1) && h >= self.tip)
    }

    /// Share of the retained window that is indexed, 0 to 100.
    pub fn percent(&self) -> f64 {
        match (self.low, self.high) {
            (Some(l), Some(h)) if self.tip >= self.target => ((h.saturating_sub(l.max(self.target)) + 1) as f64 / (self.tip - self.target + 1) as f64 * 100.0).min(100.0),
            _ => 0.0,
        }
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// The rows of a block as the node reports it with verbosity 3 (prevouts included).
pub fn parse_block(b: &Value, addresses: bool) -> Result<BlockRows> {
    let height = b["height"].as_u64().ok_or_else(|| anyhow!("block without height"))? as u32;
    let mut r = BlockRows {
        height,
        hash: b["hash"].as_str().unwrap_or("").to_string(),
        prev: b["previousblockhash"].as_str().unwrap_or("").to_string(),
        next: b["nextblockhash"].as_str().map(String::from),
        time: b["time"].as_u64().unwrap_or(0),
        size: b["size"].as_u64().unwrap_or(0),
        weight: b["weight"].as_u64().unwrap_or(0),
        n_tx: b["nTx"].as_u64().unwrap_or(0),
        difficulty: b["difficulty"].as_f64().unwrap_or(0.0),
        subsidy: blocks::subsidy(height),
        ..Default::default()
    };
    let mut rates: Vec<f64> = Vec::new();
    for (pos, t) in b["tx"].as_array().into_iter().flatten().enumerate() {
        let txid = t["txid"].as_str().unwrap_or("").to_string();
        let pos = pos as u32;
        let coinbase = pos == 0;
        if coinbase {
            r.tag = ascii_tag(t["vin"][0]["coinbase"].as_str().unwrap_or(""));
            let best = t["vout"].as_array().into_iter().flatten().filter(|o| o["scriptPubKey"]["address"].is_string()).max_by_key(|o| lep(&o["value"]).unwrap_or(0));
            r.cb_addr = best.and_then(|o| o["scriptPubKey"]["address"].as_str()).unwrap_or("").to_string();
        }
        if let Some(fee) = lep(&t["fee"]).filter(|_| !coinbase) {
            r.fees += fee;
            if let Some(v) = t["vsize"].as_u64().filter(|v| *v > 0) {
                rates.push(fee as f64 / v as f64);
            }
        }
        let (po, ps, _) = pq_counts(t);
        r.pq_out += po;
        r.pq_spends += ps;
        r.txs.push((txid.clone(), pos));
        if !addresses {
            continue;
        }
        let mut delta: HashMap<String, i64> = HashMap::new();
        for (n, o) in t["vout"].as_array().into_iter().flatten().enumerate() {
            let value = lep(&o["value"]).unwrap_or(0);
            if let Some(a) = o["scriptPubKey"]["address"].as_str() {
                r.outs.push((txid.clone(), n as u32, a.to_string(), value));
                *delta.entry(a.to_string()).or_default() += value;
            }
        }
        if !coinbase {
            for i in t["vin"].as_array().into_iter().flatten() {
                let Some(prev) = i["txid"].as_str() else { continue };
                let value = lep(&i["prevout"]["value"]).unwrap_or(0);
                let a = i["prevout"]["scriptPubKey"]["address"].as_str().unwrap_or("").to_string();
                r.ins.push((prev.to_string(), i["vout"].as_u64().unwrap_or(0) as u32, txid.clone(), a.clone(), value));
                if !a.is_empty() {
                    *delta.entry(a).or_default() -= value;
                }
            }
        }
        r.addr_tx.extend(delta.into_iter().map(|(a, d)| (a, pos, txid.clone(), d)));
    }
    rates.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (r.median, r.low, r.high) = (percentile(&rates, 0.5), percentile(&rates, 0.1), percentile(&rates, 0.9));
    Ok(r)
}

impl Chain {
    pub fn index_state(&self) -> IndexState {
        self.index.lock().unwrap().clone()
    }

    /// Runs a store call on a blocking thread.
    pub(super) async fn store_call<T: Send + 'static>(&self, f: impl FnOnce(&Store) -> Result<T> + Send + 'static) -> Result<T> {
        let s = self.store.clone().ok_or_else(|| anyhow!("no store"))?;
        tokio::task::spawn_blocking(move || f(&s)).await?
    }

    async fn read_block(&self, height: u32) -> Result<BlockRows> {
        let hash = self.rpc("getblockhash", json!([height])).await?;
        let v = self.rpc("getblock", json!([hash, 3])).await?;
        let addresses = self.cfg.index_addresses;
        tokio::task::spawn_blocking(move || parse_block(&v, addresses)).await?
    }

    pub async fn index_run(self: Arc<Self>) {
        if self.store.is_none() {
            return;
        }
        tokio::spawn(self.clone().sample_run());
        let mut rx = self.subscribe();
        let delay = Duration::from_millis(60_000 / self.cfg.backfill_blocks_per_min.max(1) as u64);
        let mut failed = false;
        let mut floor: Option<u32> = None;
        loop {
            let snap = self.snapshot();
            let mut again = false;
            if snap.c.connected && !snap.c.syncing && snap.c.tip.height > 0 {
                match self.index_step(&snap.c, &mut floor).await {
                    Ok(Step::Forward) => again = true,
                    Ok(Step::Backfill) => {
                        tokio::time::sleep(delay).await;
                        again = true;
                    }
                    Ok(Step::Idle) => {}
                    Err(e) => {
                        if !failed {
                            tracing::warn!("explorer: indexing: {e:#}");
                        }
                        failed = true;
                    }
                }
                if again {
                    failed = false;
                }
            }
            if !again {
                tokio::select! { _ = rx.changed() => {}, _ = tokio::time::sleep(Duration::from_secs(5)) => {} }
            }
        }
    }

    /// One sample of the mempool per minute for the graphs, kept for 60 days.
    async fn sample_run(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let s = self.snapshot();
            if !s.c.connected {
                continue;
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            let m = s.c.mempool.clone();
            let _ = self.store_call(move |st| st.put_mempool(now, m.count, m.vsize, m.total_fees, now - 60 * 86_400)).await;
        }
    }

    /// One unit of work: roll back a reorg, take the next block above, or read one block below.
    async fn index_step(&self, c: &Content, floor: &mut Option<u32>) -> Result<Step> {
        let target = Chain::retention_from(&self.network, c);
        let range = self.store_call(|s| s.range()).await?;
        let set = |low, high| *self.index.lock().unwrap() = IndexState { low, high, target, tip: c.tip.height };
        let Some((low, high)) = range else {
            let b = self.read_block(c.tip.height).await?;
            self.store_call(move |s| s.put(&b)).await?;
            set(Some(c.tip.height), Some(c.tip.height));
            return Ok(Step::Forward);
        };
        // the newest block in the store must still be on the node's chain
        let node_hash = if high <= c.tip.height { self.rpc("getblockhash", json!([high])).await.ok().and_then(|h| h.as_str().map(String::from)) } else { None };
        let stored = self.store_call(move |s| s.hash_at(high)).await?;
        if node_hash.is_none() || node_hash != stored {
            let from = if low >= high { low } else { high };
            tracing::info!("explorer: reorg at height {high}, rolling the index back");
            self.store_call(move |s| s.delete_from(from)).await?;
            return Ok(Step::Forward);
        }
        if target > low {
            self.store_call(move |s| s.prune(target)).await?;
        }
        let low = low.max(target);
        set(Some(low), Some(high));
        if high < c.tip.height {
            let b = self.read_block(high + 1).await?;
            if b.prev != node_hash.unwrap_or_default() {
                self.store_call(move |s| s.delete_from(high)).await?;
                return Ok(Step::Forward);
            }
            let h = b.height;
            self.store_call(move |s| s.put(&b)).await?;
            set(Some(low), Some(h));
            return Ok(Step::Forward);
        }
        if low > target.max(1) && floor.map_or(true, |f| low > f) {
            match self.read_block(low - 1).await {
                Ok(b) => {
                    let (h, next) = (b.height, b.next.clone());
                    let known = self.store_call(move |s| s.hash_at(low)).await?;
                    if next.is_some() && next != known {
                        // the chain below the store is a different one: start over
                        self.store_call(|s| s.clear()).await?;
                        return Ok(Step::Forward);
                    }
                    self.store_call(move |s| s.put(&b)).await?;
                    set(Some(h), Some(high));
                    return Ok(Step::Backfill);
                }
                Err(e) if e.to_string().contains("pruned") => *floor = Some(low),
                Err(e) => return Err(e),
            }
        }
        Ok(Step::Idle)
    }
}

pub enum Step {
    Forward,
    Backfill,
    Idle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_gives_its_transactions_outputs_inputs_and_address_changes() {
        let b = json!({"height": 10, "hash": "h10", "previousblockhash": "h9", "time": 1000, "size": 900, "weight": 3000, "nTx": 2, "difficulty": 1.5,
            "tx": [
              {"txid": "cb", "vsize": 100, "vin": [{"coinbase": "03aabb54657374696e67"}], "vout": [{"value": 5.0, "n": 0, "scriptPubKey": {"address": "M", "hex": "0014aa"}}]},
              {"txid": "t1", "vsize": 200, "fee": 0.00002, "vin": [{"txid": "old", "vout": 1, "prevout": {"value": 1.0, "scriptPubKey": {"address": "A"}}}],
               "vout": [{"value": 0.7, "n": 0, "scriptPubKey": {"address": "B"}}, {"value": 0.29998, "n": 1, "scriptPubKey": {"address": "A"}}, {"value": 0.0, "n": 2, "scriptPubKey": {"type": "nulldata"}}]}
            ]});
        let r = parse_block(&b, true).unwrap();
        assert_eq!((r.height, r.n_tx, r.fees, r.subsidy), (10, 2, 2000, 500_000_000));
        assert_eq!((r.tag.as_str(), r.cb_addr.as_str()), ("Testing", "M"));
        assert_eq!(r.txs, vec![("cb".to_string(), 0), ("t1".to_string(), 1)]);
        assert_eq!(r.outs.len(), 3);
        assert_eq!(r.ins, vec![("old".to_string(), 1, "t1".to_string(), "A".to_string(), 100_000_000)]);
        let mut a = r.addr_tx.clone();
        a.sort();
        // A paid 1.0 in and got 0.29998 back: net -0.70002
        assert_eq!(a, vec![("A".to_string(), 1, "t1".to_string(), -70_002_000), ("B".to_string(), 1, "t1".to_string(), 70_000_000), ("M".to_string(), 0, "cb".to_string(), 500_000_000)]);
        assert_eq!(r.median, 10.0);
        let without = parse_block(&b, false).unwrap();
        assert!(without.outs.is_empty() && without.ins.is_empty() && without.txs.len() == 2);
    }

    #[test]
    fn progress_counts_the_indexed_share_of_the_retained_window() {
        let mut s = IndexState { low: Some(150), high: Some(200), target: 100, tip: 200 };
        assert!(!s.complete());
        assert_eq!(s.percent().round(), 50.0);
        s.low = Some(100);
        assert!(s.complete());
        assert_eq!(s.percent(), 100.0);
        assert_eq!(IndexState::default().percent(), 0.0);
    }
}
