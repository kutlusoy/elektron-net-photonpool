use super::{histogram, lepton_per_vb, Chain, Content, Fees, Snapshot, Tip, TARGET_ECONOMY, TARGET_FASTEST, TARGET_HALF_HOUR, TARGET_HOUR};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LEPTONS: f64 = 1e8;

impl Chain {
    /// Node call that waits for one of the few slots reserved for the explorer.
    pub(super) async fn rpc(&self, method: &str, params: Value) -> Result<Value> {
        let _slot = self.sem.acquire().await?;
        self.node.call(method, params).await
    }

    pub async fn run(self: Arc<Self>) {
        let poll = Duration::from_millis(self.cfg.poll_ms);
        let hist_every = Duration::from_secs(self.cfg.histogram_secs);
        let mut content = Content::default();
        let mut last_hist: Option<Instant> = None;
        let mut down = false;
        loop {
            tokio::time::sleep(poll).await;
            let due = last_hist.map_or(true, |t| t.elapsed() >= hist_every);
            let next = match self.cycle(&content, due).await {
                Ok((c, refreshed)) => {
                    if down {
                        tracing::info!("explorer: node link restored");
                        down = false;
                    }
                    if refreshed {
                        last_hist = Some(Instant::now());
                    }
                    c
                }
                Err(e) => {
                    if !down {
                        tracing::warn!("explorer: node link lost: {e:#}");
                        down = true;
                    }
                    Content { connected: false, ..content.clone() }
                }
            };
            if next != content {
                content = next.clone();
                let seq = self.snap.borrow().seq + 1;
                self.snap.send_replace(Arc::new(Snapshot { seq, c: next }));
            }
        }
    }

    /// One poll: the tip, the mempool totals, and (when due or on a new block) the fee histogram and the fee estimates.
    /// Returns the new content and whether the histogram part was refreshed.
    pub(super) async fn cycle(&self, prev: &Content, histogram_due: bool) -> Result<(Content, bool)> {
        let mut c = prev.clone();
        c.connected = true;
        let best = self.rpc("getbestblockhash", json!([])).await?.as_str().ok_or_else(|| anyhow!("bad getbestblockhash"))?.to_string();
        let new_tip = best != prev.tip.hash;
        if new_tip {
            let info = self.rpc("getblockchaininfo", json!([])).await?;
            let header = self.rpc("getblockheader", json!([best])).await?;
            c.chain = info["chain"].as_str().unwrap_or("").to_string();
            c.syncing = info["initialblockdownload"].as_bool().unwrap_or(false);
            c.prune_height = info["pruneheight"].as_u64().unwrap_or(0) as u32;
            c.difficulty = info["difficulty"].as_f64().unwrap_or(0.0);
            c.tip = Tip { height: header["height"].as_u64().unwrap_or(0) as u32, hash: best, time: header["time"].as_u64().unwrap_or(0) };
            c.recent = self.recent_blocks(&prev.recent, c.tip.height).await;
            if let Ok(e) = self.epoch(&c.tip, &prev.epoch).await {
                c.epoch = e;
            }
        }
        let mi = self.rpc("getmempoolinfo", json!([])).await?;
        let min_coin = mi["mempoolminfee"].as_f64().unwrap_or(0.0).max(mi["minrelaytxfee"].as_f64().unwrap_or(0.0));
        c.mempool.count = mi["size"].as_u64().unwrap_or(0);
        c.mempool.vsize = mi["bytes"].as_u64().unwrap_or(0);
        c.mempool.total_fees = (mi["total_fee"].as_f64().unwrap_or(0.0) * LEPTONS).round() as i64;
        c.mempool.min_fee = lepton_per_vb(min_coin);
        let refresh = new_tip || histogram_due;
        if refresh {
            (c.mempool.histogram, c.mempool.projected, c.mempool.rest) = self.mempool_model().await?;
            c.mempool.histogram_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            c.fees = self.fees(c.mempool.min_fee).await;
        }
        Ok((c, refresh))
    }

    /// Reads every mempool transaction once: the fee histogram and the projected blocks. The CPU work runs off the async threads (they are shared with the pool).
    async fn mempool_model(&self) -> Result<(Vec<super::Bucket>, Vec<super::model::Proj>, super::model::Rest)> {
        let pool = self.rpc("getrawmempool", json!([true])).await?;
        let blocks = self.cfg.projected_blocks;
        tokio::task::spawn_blocking(move || {
            let map = pool.as_object().ok_or_else(|| anyhow!("bad getrawmempool"))?;
            let entries = super::model::parse_entries(map);
            let hist = histogram(entries.iter().map(|e| (e.fee, e.weight.div_ceil(4))));
            let (proj, rest) = super::model::project(&entries, blocks, super::model::BLOCK_WEIGHT);
            Ok((hist, proj, rest))
        })
        .await?
    }

    /// Fee estimates of the node; a target the node cannot answer yet falls back to the minimum fee.
    async fn fees(&self, minimum: f64) -> Fees {
        let one = |target: u32| async move {
            let v = self.rpc("estimatesmartfee", json!([target])).await.ok()?;
            v["feerate"].as_f64().map(lepton_per_vb)
        };
        let (f, h, o, e) = tokio::join!(one(TARGET_FASTEST), one(TARGET_HALF_HOUR), one(TARGET_HOUR), one(TARGET_ECONOMY));
        let estimated = f.is_some() && h.is_some() && o.is_some() && e.is_some();
        let pick = |v: Option<f64>| v.unwrap_or(minimum).max(minimum);
        Fees { fastest: pick(f), half_hour: pick(h), hour: pick(o), economy: pick(e), minimum, estimated }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::rpc::NodeRpc;
    use axum::routing::post;
    use axum::Json;

    const TIP: &str = "aa00000000000000000000000000000000000000000000000000000000000001";

    fn answer(method: &str, params: &Value) -> Value {
        match method {
            "getbestblockhash" => json!(TIP),
            "getblockchaininfo" => json!({"chain": "regtest", "initialblockdownload": false, "pruneheight": 1234, "difficulty": 12.5}),
            "getblockheader" => json!({"height": 150, "time": 1_700_000_000u64}),
            "getblockhash" => json!("bb00000000000000000000000000000000000000000000000000000000000002"),
            "getblockstats" => json!({"blockhash": format!("{:064x}", params[0].as_u64().unwrap()), "height": params[0], "time": 1_700_000_000u64 - (150 - params[0].as_u64().unwrap()) * 60, "txs": 12, "total_size": 3000, "total_weight": 9000, "totalfee": 4200, "subsidy": 500_000_000, "feerate_percentiles": [1.0, 2.0, 5.0, 9.0, 20.0]}),
            "getmempoolinfo" => json!({"size": 3, "bytes": 600, "total_fee": 0.00006, "mempoolminfee": 0.00001, "minrelaytxfee": 0.00001}),
            "getrawmempool" => json!({
                "t1": {"vsize": 200, "fees": {"base": 0.000002}},
                "t2": {"vsize": 200, "fees": {"base": 0.00002}},
                "t3": {"vsize": 200, "fees": {"base": 0.00004}},
            }),
            "estimatesmartfee" if params[0] == 144 => json!({"errors": ["Insufficient data or no feerate found"], "blocks": 0}),
            "estimatesmartfee" => json!({"feerate": 0.0001, "blocks": params[0]}),
            _ => Value::Null,
        }
    }

    async fn mock_node() -> String {
        let app = axum::Router::new().route("/", post(|Json(req): Json<Value>| async move { Json(json!({"result": answer(req["method"].as_str().unwrap(), &req["params"]), "error": null, "id": req["id"]})) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    fn chain_for(url: &str) -> Arc<Chain> {
        let cfg: Config = toml::from_str(&format!("[service]\nmode = \"mempool\"\n[node]\nrpc_url = \"{url}\"\nauth = \"u:p\"\n[pool]\nnetwork = \"regtest\"\n")).unwrap();
        Chain::new(&cfg, NodeRpc::new(url, "u:p").unwrap(), None)
    }

    #[tokio::test]
    async fn a_cycle_reads_tip_mempool_histogram_and_fees() {
        let chain = chain_for(&mock_node().await);
        let (c, refreshed) = chain.cycle(&Content::default(), true).await.unwrap();
        assert!(refreshed && c.connected && !c.syncing);
        assert_eq!((c.chain.as_str(), c.tip.height, c.tip.hash.as_str(), c.tip.time, c.prune_height), ("regtest", 150, TIP, 1_700_000_000, 1234));
        assert_eq!(Chain::retention_from("regtest", &c), 1234);
        assert_eq!(c.difficulty, 12.5);
        // the last 30 blocks, oldest first, read with getblockstats
        assert_eq!((c.recent.len(), c.recent[0].height, c.recent[29].height, c.recent[29].median, c.recent[29].txs), (30, 121, 150, 5.0, 12));
        assert_eq!((c.epoch.start_height, c.epoch.blocks_in), (0, 150));
        // three transactions of 800 weight fit in the first projected block
        assert_eq!((c.mempool.projected.len(), c.mempool.projected[0].n_tx, c.mempool.rest.n_tx), (1, 3, 0));
        assert_eq!((c.mempool.count, c.mempool.vsize, c.mempool.total_fees, c.mempool.min_fee), (3, 600, 6000, 1.0));
        let at = |f: f64| c.mempool.histogram.iter().find(|b| b.fee == f).unwrap().count;
        assert_eq!((at(1.0), at(10.0), at(20.0)), (1, 1, 1));
        // the estimates the node answers are used, the one it cannot answer yet falls back to the minimum fee
        assert_eq!((c.fees.fastest, c.fees.half_hour, c.fees.hour, c.fees.economy, c.fees.minimum, c.fees.estimated), (10.0, 10.0, 10.0, 1.0, 1.0, false));
    }

    #[tokio::test]
    async fn an_unchanged_chain_gives_the_same_content_and_skips_the_histogram() {
        let chain = chain_for(&mock_node().await);
        let (first, _) = chain.cycle(&Content::default(), true).await.unwrap();
        let (second, refreshed) = chain.cycle(&first, false).await.unwrap();
        assert!(!refreshed);
        assert_eq!(first, second);
    }

    #[tokio::test]
    async fn an_unreachable_node_is_an_error() {
        let chain = chain_for("http://127.0.0.1:9");
        assert!(chain.cycle(&Content::default(), true).await.is_err());
    }

    #[tokio::test]
    async fn the_run_loop_publishes_a_snapshot() {
        let mut cfg: Config = toml::from_str("[service]\nmode = \"mempool\"\n[node]\nrpc_url = \"http://127.0.0.1:9\"\nauth = \"u:p\"\n[explorer]\npoll_ms = 200\n[pool]\nnetwork = \"regtest\"\n").unwrap();
        let url = mock_node().await;
        cfg.node.rpc_url = url.clone();
        let chain = Chain::new(&cfg, NodeRpc::new(&url, "u:p").unwrap(), None);
        let mut rx = chain.subscribe();
        tokio::spawn(chain.clone().run());
        tokio::time::timeout(Duration::from_secs(5), rx.changed()).await.unwrap().unwrap();
        let s = chain.snapshot();
        assert!(s.seq >= 1 && s.c.connected && s.c.tip.height == 150 && s.c.fees.fastest == 10.0);
    }
}
