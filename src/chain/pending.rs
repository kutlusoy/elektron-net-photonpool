//! Unconfirmed transactions per address: the mempool is followed in the background (new transactions are read once, mined or dropped ones leave)
//! and the address page asks this table. Only addresses, values and a few figures are kept.
//! A transaction that leaves the mempool without being mined and whose inputs another mempool transaction now spends was replaced (RBF).
use super::detail::lep;
use super::store::Replaced;
use super::Chain;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(2);
const PER_CYCLE: usize = 30;
const TRACK_MAX: usize = 50_000;
const SHOWN: usize = 25;
/// How long a vanished transaction waits for the transaction that replaced it to show up.
const LIMBO: Duration = Duration::from_secs(90);
const KEEP_REPLACED_SECS: i64 = 30 * 86_400;
const MINED_BLOCKS: usize = 3;

#[derive(Default)]
pub struct Pending {
    txs: HashMap<String, Tx>,
    total: usize,
    tip: String,
    mined: HashSet<String>,
    limbo: Vec<(String, Tx, Instant)>,
}

#[derive(Clone)]
struct Tx {
    spends: Vec<String>,
    ins: Vec<(String, i64)>,
    outs: Vec<(String, i64)>,
    fee: i64,
    vsize: u64,
    time: u64,
    rbf: bool,
}

/// BIP125 signalling: the node's flag where it still reports one, else an input sequence below 0xfffffffe.
pub(super) fn signals_rbf(tx: &Value, entry: &Value) -> bool {
    entry["bip125-replaceable"].as_bool().unwrap_or_else(|| tx["vin"].as_array().into_iter().flatten().any(|i| i["sequence"].as_u64().is_some_and(|q| q < 0xffff_fffe)))
}

/// A mempool transaction (`getrawmempool`/`getmempoolentry` figures and `getrawtransaction` verbosity 2 for the addresses).
fn parse(tx: &Value, entry: &Value) -> Tx {
    let side = |items: &Value, prevout: bool| -> Vec<(String, i64)> {
        items
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let o = if prevout { &i["prevout"] } else { i };
                Some((o["scriptPubKey"]["address"].as_str()?.to_ascii_lowercase(), lep(&o["value"])?))
            })
            .collect()
    };
    Tx {
        spends: tx["vin"].as_array().into_iter().flatten().filter_map(|i| Some(format!("{}:{}", i["txid"].as_str()?, i["vout"].as_u64()?))).collect(),
        ins: side(&tx["vin"], true),
        outs: side(&tx["vout"], false),
        fee: lep(&entry["fees"]["base"]).unwrap_or(0),
        vsize: entry["vsize"].as_u64().unwrap_or(0),
        time: entry["time"].as_u64().unwrap_or(0),
        rbf: signals_rbf(tx, entry),
    }
}

impl Pending {
    /// Matches vanished, unmined transactions with the transaction that now spends the same outputs; gives up after `LIMBO`.
    fn settle(&mut self, now_secs: i64) -> Vec<Replaced> {
        let owner: HashMap<&str, &String> = self.txs.iter().flat_map(|(id, t)| t.spends.iter().map(move |o| (o.as_str(), id))).collect();
        let mut found = Vec::new();
        let mut keep = Vec::new();
        for (id, tx, since) in std::mem::take(&mut self.limbo) {
            match tx.spends.iter().find_map(|o| owner.get(o.as_str()).copied()) {
                Some(by) => {
                    let b = &self.txs[by];
                    found.push(Replaced { txid: id, by: by.clone(), time: now_secs, fee: tx.fee, vsize: tx.vsize, by_fee: b.fee, by_vsize: b.vsize, signalled: tx.rbf });
                }
                None if since.elapsed() < LIMBO => keep.push((id, tx, since)),
                None => {}
            }
        }
        self.limbo = keep;
        found
    }

    fn for_address(&self, addr: &str) -> Value {
        let mut hits: Vec<(&String, &Tx, i64)> = self
            .txs
            .iter()
            .filter_map(|(id, t)| {
                let got: i64 = t.outs.iter().filter(|o| o.0 == addr).map(|o| o.1).sum();
                let sent: i64 = t.ins.iter().filter(|o| o.0 == addr).map(|o| o.1).sum();
                (t.outs.iter().any(|o| o.0 == addr) || t.ins.iter().any(|o| o.0 == addr)).then_some((id, t, got - sent))
            })
            .collect();
        hits.sort_by(|a, b| b.1.time.cmp(&a.1.time).then(a.0.cmp(b.0)));
        let delta: i64 = hits.iter().map(|h| h.2).sum();
        let txs: Vec<Value> = hits
            .iter()
            .take(SHOWN)
            .map(|(id, t, d)| json!({"txid": id, "delta": d, "fee": t.fee, "vsize": t.vsize, "rate": if t.vsize > 0 { t.fee as f64 / t.vsize as f64 } else { 0.0 }, "time": t.time, "rbf": t.rbf}))
            .collect();
        json!({"count": hits.len(), "delta": delta, "txs": txs, "tracked": self.txs.len(), "total": self.total, "complete": self.total <= TRACK_MAX && self.txs.len() >= self.total})
    }
}

impl Chain {
    pub(super) fn pending_for(&self, addr: &str) -> Value {
        self.pending.lock().unwrap().for_address(addr)
    }

    pub async fn pending_run(self: Arc<Self>) {
        if self.store.is_none() {
            return;
        }
        loop {
            tokio::time::sleep(EVERY).await;
            if self.snapshot().c.connected {
                self.pending_sync().await;
            }
        }
    }

    /// The transaction ids of the newest blocks: whatever left the mempool inside one of them was mined, not replaced.
    async fn recent_mined(&self, tip: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut hash = tip.to_string();
        for _ in 0..MINED_BLOCKS {
            let Ok(b) = self.rpc("getblock", json!([hash, 1])).await else { break };
            out.extend(b["tx"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)));
            match b["previousblockhash"].as_str() {
                Some(p) => hash = p.to_string(),
                None => break,
            }
        }
        out
    }

    async fn pending_sync(&self) {
        let Ok(list) = self.rpc("getrawmempool", json!([false])).await else { return };
        let ids: Vec<String> = list.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        let tip = self.snapshot().c.tip.hash.clone();
        let known_tip = self.pending.lock().unwrap().tip.clone();
        let fresh = if tip != known_tip && !tip.is_empty() { Some(self.recent_mined(&tip).await) } else { None };
        let missing: Vec<String> = {
            let mut p = self.pending.lock().unwrap();
            if let Some(m) = fresh {
                p.mined = m;
                p.tip = tip;
            }
            let now: HashSet<&String> = ids.iter().collect();
            let gone: Vec<String> = p.txs.keys().filter(|k| !now.contains(k)).cloned().collect();
            for id in gone {
                if let Some(t) = p.txs.remove(&id) {
                    if !p.mined.contains(&id) {
                        p.limbo.push((id, t, Instant::now()));
                    }
                }
            }
            p.total = ids.len();
            if ids.len() > TRACK_MAX {
                return;
            }
            ids.iter().filter(|i| !p.txs.contains_key(*i)).take(PER_CYCLE).cloned().collect()
        };
        for id in missing {
            let (tx, entry) = tokio::join!(self.rpc("getrawtransaction", json!([id, 2])), self.rpc("getmempoolentry", json!([id])));
            if let (Ok(tx), Ok(entry)) = (tx, entry) {
                self.pending.lock().unwrap().txs.insert(id, parse(&tx, &entry));
            }
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let found = self.pending.lock().unwrap().settle(now);
        for r in found {
            let _ = self.store_call(move |s| s.put_replaced(&r, now - KEEP_REPLACED_SECS)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_sees_what_it_receives_and_spends_in_the_mempool() {
        let a = json!({"vin": [{"sequence": 1, "prevout": {"value": 2.0, "scriptPubKey": {"address": "rbe1mine"}}}], "vout": [{"value": 0.5, "scriptPubKey": {"address": "rbe1other"}}, {"value": 1.4999, "scriptPubKey": {"address": "rbe1mine"}}]});
        let b = json!({"vin": [{"prevout": {"value": 1.0, "scriptPubKey": {"address": "rbe1other"}}}], "vout": [{"value": 0.9999, "scriptPubKey": {"address": "rbe1mine"}}]});
        let e = |t: u64| json!({"fees": {"base": 0.0001}, "vsize": 200, "time": t});
        let mut p = Pending::default();
        p.txs.insert("a".into(), parse(&a, &e(10)));
        p.txs.insert("b".into(), parse(&b, &e(20)));
        p.total = 2;
        let v = p.for_address("rbe1mine");
        assert_eq!((v["count"].as_u64(), v["complete"].as_bool()), (Some(2), Some(true)));
        // -0.5001 from tx a (spends 2, gets 1.4999 back) and +0.9999 from tx b
        assert_eq!(v["delta"].as_i64(), Some(-50_010_000 + 99_990_000));
        assert_eq!(v["txs"][0]["txid"], "b");
        assert_eq!((v["txs"][0]["rate"].as_f64(), v["txs"][0]["rbf"].as_bool(), v["txs"][1]["rbf"].as_bool()), (Some(50.0), Some(false), Some(true)));
        assert_eq!(p.for_address("rbe1nobody")["count"], 0);
    }

    fn tx(spends: &[&str], fee: i64, rbf: bool) -> Tx {
        Tx { spends: spends.iter().map(|s| s.to_string()).collect(), ins: vec![], outs: vec![], fee, vsize: 200, time: 1, rbf }
    }

    #[test]
    fn a_vanished_transaction_is_replaced_only_when_another_one_takes_its_inputs() {
        let mut p = Pending::default();
        p.txs.insert("new".into(), tx(&["a:0", "b:1"], 3000, false));
        p.limbo.push(("old".into(), tx(&["a:0"], 1000, true), Instant::now()));
        p.limbo.push(("evicted".into(), tx(&["z:0"], 500, false), Instant::now()));
        let found = p.settle(77);
        assert_eq!(found, vec![Replaced { txid: "old".into(), by: "new".into(), time: 77, fee: 1000, vsize: 200, by_fee: 3000, by_vsize: 200, signalled: true }]);
        // the unmatched one keeps waiting for its replacement and then is forgotten
        assert_eq!(p.limbo.len(), 1);
        p.limbo[0].2 = Instant::now() - LIMBO - Duration::from_secs(1);
        assert!(p.settle(78).is_empty() && p.limbo.is_empty());
    }
}
