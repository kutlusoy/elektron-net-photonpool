//! Unconfirmed transactions per address: the mempool is followed in the background (new transactions are read once, mined or dropped ones leave)
//! and the address page asks this table. Only addresses, values and a few figures are kept.
use super::detail::lep;
use super::Chain;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(2);
const PER_CYCLE: usize = 30;
const TRACK_MAX: usize = 50_000;
const SHOWN: usize = 25;

#[derive(Default)]
pub struct Pending {
    txs: HashMap<String, Tx>,
    total: usize,
}

struct Tx {
    ins: Vec<(String, i64)>,
    outs: Vec<(String, i64)>,
    fee: i64,
    vsize: u64,
    time: u64,
    rbf: bool,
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
        ins: side(&tx["vin"], true),
        outs: side(&tx["vout"], false),
        fee: lep(&entry["fees"]["base"]).unwrap_or(0),
        vsize: entry["vsize"].as_u64().unwrap_or(0),
        time: entry["time"].as_u64().unwrap_or(0),
        rbf: entry["bip125-replaceable"].as_bool().unwrap_or(false),
    }
}

impl Pending {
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
        if !self.has_address_index() {
            return;
        }
        loop {
            tokio::time::sleep(EVERY).await;
            if self.snapshot().c.connected {
                self.pending_sync().await;
            }
        }
    }

    async fn pending_sync(&self) {
        let Ok(list) = self.rpc("getrawmempool", json!([false])).await else { return };
        let ids: Vec<String> = list.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        let missing: Vec<String> = {
            let mut p = self.pending.lock().unwrap();
            let now: HashSet<&String> = ids.iter().collect();
            p.txs.retain(|k, _| now.contains(k));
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_sees_what_it_receives_and_spends_in_the_mempool() {
        let a = json!({"vin": [{"prevout": {"value": 2.0, "scriptPubKey": {"address": "rbe1mine"}}}], "vout": [{"value": 0.5, "scriptPubKey": {"address": "rbe1other"}}, {"value": 1.4999, "scriptPubKey": {"address": "rbe1mine"}}]});
        let b = json!({"vin": [{"prevout": {"value": 1.0, "scriptPubKey": {"address": "rbe1other"}}}], "vout": [{"value": 0.9999, "scriptPubKey": {"address": "rbe1mine"}}]});
        let e = |t: u64| json!({"fees": {"base": 0.0001}, "vsize": 200, "time": t, "bip125-replaceable": true});
        let mut p = Pending::default();
        p.txs.insert("a".into(), parse(&a, &e(10)));
        p.txs.insert("b".into(), parse(&b, &e(20)));
        p.total = 2;
        let v = p.for_address("rbe1mine");
        assert_eq!((v["count"].as_u64(), v["complete"].as_bool()), (Some(2), Some(true)));
        // -0.5001 from tx a (spends 2, gets 1.4999 back) and +0.9999 from tx b
        assert_eq!(v["delta"].as_i64(), Some(-50_010_000 + 99_990_000));
        assert_eq!(v["txs"][0]["txid"], "b");
        assert_eq!((v["txs"][0]["rate"].as_f64(), v["txs"][0]["rbf"].as_bool()), (Some(50.0), Some(true)));
        assert_eq!(p.for_address("rbe1nobody")["count"], 0);
    }
}
