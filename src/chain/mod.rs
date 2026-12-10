//! Mempool and chain explorer module: follows the node, keeps an immutable snapshot of tip, mempool and fees, and serves it read-only.
//! It owns its node connection and shares no lock with the pool (doc-elektron/guideline-mempool-module.md, section 6).

mod blocks;
mod compat;
mod export;
pub mod detail;
mod fiat;
mod indexer;
mod model;
mod pending;
pub mod pools;
mod poll;
mod stats;
mod storage;
pub mod store;
pub mod web;

use crate::config::{Config, ExplorerCfg};
use crate::rpc::NodeRpc;
use store::Store;
pub use blocks::{BlockInfo, Epoch};
use anyhow::{bail, Context, Result};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use tokio::sync::{watch, Semaphore};

/// Blocks the node keeps (consensus: `MandatoryPruneDepth`); older blocks cannot be shown.
/// Mandatory prune depth per network (`MandatoryPruneDepth` in the node's chainparams).
/// Blocks after the activation height until PQ payments are confirmed (EIP-2).
pub const PQ_CONFIRMATIONS: i64 = 6;

pub fn prune_depth(network: &str) -> u32 {
    match network {
        "mainnet" | "testnet4" => 197_280,
        "regtest" => 100,
        _ => 300,
    }
}

/// Test networks allow minimum difficulty blocks, so block times and the difficulty forecast are unreliable there.
pub fn min_difficulty_rule(network: &str) -> bool {
    network != "mainnet"
}

/// Lower bounds of the fee histogram buckets in leptons per virtual byte.
pub const BUCKETS: [f64; 38] = [
    1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 125.0, 150.0, 175.0, 200.0, 250.0, 300.0, 350.0, 400.0, 500.0, 600.0, 700.0,
    800.0, 900.0, 1000.0, 1200.0, 1400.0, 1600.0, 1800.0, 2000.0,
];

/// Confirmation targets in blocks for the fee estimates (blocks come every 60 s).
pub const TARGET_FASTEST: u32 = 1;
pub const TARGET_HALF_HOUR: u32 = 30;
pub const TARGET_HOUR: u32 = 60;
pub const TARGET_ECONOMY: u32 = 144;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tip {
    pub height: u32,
    pub hash: String,
    pub time: u64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Bucket {
    /// Lower bound of the bucket in leptons per virtual byte.
    pub fee: f64,
    pub vsize: u64,
    pub count: u64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Mempool {
    pub count: u64,
    pub vsize: u64,
    pub total_fees: i64,
    /// Lowest fee rate the node still accepts, leptons per virtual byte.
    pub min_fee: f64,
    pub histogram: Vec<Bucket>,
    pub histogram_at: u64,
    pub projected: Vec<model::Proj>,
    pub rest: model::Rest,
}

/// Recommended fee rates in leptons per virtual byte.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Fees {
    pub fastest: f64,
    pub half_hour: f64,
    pub hour: f64,
    pub economy: f64,
    pub minimum: f64,
    /// False while the node has too little data and the minimum fee is shown instead.
    pub estimated: bool,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Content {
    pub connected: bool,
    pub syncing: bool,
    pub chain: String,
    pub tip: Tip,
    pub prune_height: u32,
    pub difficulty: f64,
    pub epoch: Epoch,
    pub recent: Vec<BlockInfo>,
    pub mempool: Mempool,
    pub fees: Fees,
}

/// One immutable view of the chain; replaced as a whole whenever something in it changes.
#[derive(Default, Debug)]
pub struct Snapshot {
    pub seq: u64,
    pub c: Content,
}

pub struct Chain {
    pub cfg: ExplorerCfg,
    pub network: String,
    pub name: String,
    pub service: &'static str,
    pub pool: bool,
    node: NodeRpc,
    sem: Semaphore,
    cache: std::sync::Mutex<Vec<(String, Arc<serde_json::Value>)>>,
    snap: watch::Sender<Arc<Snapshot>>,
    store: Option<Arc<Store>>,
    pools: pools::Pools,
    fiat: fiat::Fiat,
    pending: std::sync::Mutex<pending::Pending>,
    scan: tokio::sync::Mutex<detail::ScanState>,
    storage: std::sync::Mutex<Option<Arc<serde_json::Value>>>,
    index: std::sync::Mutex<indexer::IndexState>,
    pub hrp: &'static str,
    pub streams: AtomicUsize,
}

impl Chain {
    /// Connects to the node and checks that it is on the configured network. A node that is still syncing is fine: the explorer shows it.
    pub async fn connect(cfg: &Config) -> Result<Arc<Chain>> {
        let net = cfg.network()?;
        let node = NodeRpc::new(&cfg.node.rpc_url, &cfg.node.auth)?;
        let (chain, _, _) = node.chain_info().await.context("cannot reach the node")?;
        if chain != net.chain {
            bail!("node is on chain {chain}, config says {}", cfg.pool.network);
        }
        let store = if cfg.explorer.db_path.is_empty() { None } else { Some(Arc::new(Store::open(&cfg.explorer.db_path).with_context(|| format!("cannot open {}", cfg.explorer.db_path))?)) };
        Ok(Self::new(cfg, node, store))
    }

    fn new(cfg: &Config, node: NodeRpc, store: Option<Arc<Store>>) -> Arc<Chain> {
        let (snap, _) = watch::channel(Arc::new(Snapshot::default()));
        Arc::new(Chain {
            cfg: cfg.explorer.clone(),
            network: cfg.pool.network.clone(),
            name: cfg.public.name.clone(),
            service: match cfg.service.mode {
                crate::config::ServiceMode::Pool => "pool",
                crate::config::ServiceMode::Mempool => "mempool",
                crate::config::ServiceMode::Both => "both",
            },
            pool: cfg.runs_pool(),
            sem: Semaphore::new(cfg.explorer.rpc_max_concurrent),
            cache: std::sync::Mutex::new(Vec::new()),
            node,
            snap,
            store,
            pools: pools::Pools::new(cfg),
            fiat: fiat::Fiat::new(&cfg.explorer),
            pending: Default::default(),
            scan: Default::default(),
            storage: Default::default(),
            index: std::sync::Mutex::new(Default::default()),
            hrp: cfg.network().map(|n| n.hrp).unwrap_or("be"),
            streams: AtomicUsize::new(0),
        })
    }

    pub fn has_address_index(&self) -> bool {
        self.store.is_some() && self.cfg.index_addresses
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snap.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.snap.subscribe()
    }

    /// True once PQ spends are standard: the published activation height plus the confirmation depth of the EIP.
    pub fn pq_active(&self, tip_height: u32) -> bool {
        self.cfg.pq_activation_height >= 0 && tip_height as i64 >= self.cfg.pq_activation_height + PQ_CONFIRMATIONS
    }

    /// First block the node still has: what it reports, else tip minus the retention depth.
    pub fn retention_from(network: &str, c: &Content) -> u32 {
        if c.prune_height > 0 { c.prune_height } else { c.tip.height.saturating_sub(prune_depth(network)) }
    }
}

/// Histogram over (fee in leptons, virtual size) pairs; empty buckets are kept so the shape is stable.
pub fn histogram(entries: impl Iterator<Item = (u64, u64)>) -> Vec<Bucket> {
    let mut out: Vec<Bucket> = BUCKETS.iter().map(|f| Bucket { fee: *f, vsize: 0, count: 0 }).collect();
    for (fee, vsize) in entries {
        if vsize == 0 {
            continue;
        }
        let rate = fee as f64 / vsize as f64;
        let i = BUCKETS.partition_point(|b| *b <= rate).saturating_sub(1);
        out[i].vsize += vsize;
        out[i].count += 1;
    }
    out
}

/// Node fee rates are coins per 1000 virtual bytes; the explorer shows leptons per virtual byte.
pub fn lepton_per_vb(coin_per_kvb: f64) -> f64 {
    (coin_per_kvb * 1e5 * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fee_rates_convert_from_coins_per_kvb() {
        assert_eq!(lepton_per_vb(0.00001), 1.0);
        assert_eq!(lepton_per_vb(0.0001234), 12.34);
        assert_eq!(lepton_per_vb(0.0), 0.0);
    }

    #[test]
    fn histogram_puts_transactions_into_their_bucket() {
        // 1 lepton/vB, 10 lepton/vB (twice), 11.9 lepton/vB (still the 10 bucket), 5000 lepton/vB (top bucket), below 1 lepton/vB (lowest bucket), size 0 is skipped
        let h = histogram([(100, 100), (1000, 100), (2000, 200), (1190, 100), (500_000, 100), (50, 100), (10, 0)].into_iter());
        assert_eq!(h.len(), BUCKETS.len());
        let at = |f: f64| h.iter().find(|b| b.fee == f).unwrap();
        assert_eq!((at(1.0).count, at(1.0).vsize), (2, 200));
        assert_eq!((at(10.0).count, at(10.0).vsize), (3, 400));
        assert_eq!((at(2000.0).count, at(2000.0).vsize), (1, 100));
        assert_eq!(h.iter().map(|b| b.count).sum::<u64>(), 6);
    }

    #[test]
    fn retention_follows_the_node_or_the_depth() {
        let mut c = Content::default();
        c.tip.height = 300_000;
        assert_eq!(Chain::retention_from("mainnet", &c), 300_000 - 197_280);
        assert_eq!(Chain::retention_from("testnet4", &c), 300_000 - 197_280);
        assert_eq!(Chain::retention_from("testnet", &c), 300_000 - 300);
        assert_eq!(Chain::retention_from("regtest", &c), 300_000 - 100);
        c.prune_height = 123_456;
        assert_eq!(Chain::retention_from("mainnet", &c), 123_456);
        c.prune_height = 0;
        c.tip.height = 100;
        assert_eq!(Chain::retention_from("mainnet", &c), 0);
        assert!(!min_difficulty_rule("mainnet") && min_difficulty_rule("testnet4") && min_difficulty_rule("testnet"));
    }
}
