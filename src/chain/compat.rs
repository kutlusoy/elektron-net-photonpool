//! A subset of the mempool.space REST API (`/api/...`) on top of the explorer views, so wallets and scripts written for that API work
//! against this node. Amounts are leptons where mempool.space says satoshi, fee rates lepton per virtual byte. Anything not listed in
//! `doc-elektron/guideline-mempool-module.md` section 8.3 is not served.
use super::detail::DetailError;
use super::Chain;
use serde_json::{json, Value};

type Res<T> = Result<T, DetailError>;

/// `/api/v1/fees/recommended`
pub fn fees(f: &Value) -> Value {
    json!({"fastestFee": f["fastestFee"], "halfHourFee": f["halfHourFee"], "hourFee": f["hourFee"], "economyFee": f["economyFee"], "minimumFee": f["minimumFee"]})
}

/// `/api/mempool`: `fee_histogram` is `[fee rate, vsize]` pairs, highest fee rate first.
pub fn mempool(m: &Value) -> Value {
    let hist: Vec<Value> = m["histogram"].as_array().into_iter().flatten().rev().filter(|b| b["vsize"].as_u64().unwrap_or(0) > 0).map(|b| json!([b["fee"], b["vsize"]])).collect();
    json!({"count": m["count"], "vsize": m["vsize"], "total_fee": m["totalFees"], "fee_histogram": hist})
}

/// `/api/v1/fees/mempool-blocks`
pub fn mempool_blocks(p: &Value) -> Value {
    Value::Array(p["blocks"].as_array().into_iter().flatten().map(|b| {
        let vsize = b["weight"].as_u64().unwrap_or(0).div_ceil(4);
        json!({"blockSize": vsize, "blockVSize": vsize, "nTx": b["nTx"], "totalFees": b["totalFees"], "medianFee": b["medianFee"], "feeRange": b["feeRange"]})
    }).collect())
}

/// `/api/v1/difficulty-adjustment`
pub fn difficulty_adjustment(d: &Value, now: u64) -> Value {
    let e = &d["epoch"];
    let remaining = e["remainingBlocks"].as_u64().unwrap_or(0);
    let est = e["estTime"].as_u64().unwrap_or(0);
    json!({
        "progressPercent": e["progress"].as_f64().map(|p| p * 100.0), "difficultyChange": e["changePct"], "estimatedRetargetDate": est * 1000,
        "remainingBlocks": remaining, "remainingTime": est.saturating_sub(now) * 1000, "nextRetargetHeight": e["startHeight"].as_u64().unwrap_or(0) + e["blocksTotal"].as_u64().unwrap_or(0),
        "timeAvg": e["blockTime"].as_f64().map(|t| t * 1000.0), "timeOffset": 0,
    })
}

/// A block as in `/api/block/:hash` and `/api/v1/blocks`.
pub fn block(b: &Value) -> Value {
    json!({
        "id": b["hash"], "height": b["height"], "version": b["version"], "timestamp": b["time"], "tx_count": b["nTx"], "size": b["size"], "weight": b["weight"],
        "merkle_root": b["merkleRoot"], "previousblockhash": b["prev"], "mediantime": b["medianTime"], "nonce": b["nonce"],
        "bits": u32::from_str_radix(b["bits"].as_str().unwrap_or("0"), 16).unwrap_or(0), "difficulty": b["difficulty"],
        "extras": {"totalFees": b["totalFees"], "medianFee": b["medianFee"], "feeRange": b["feeRange"], "pool": b["pool"].as_str().map(|n| json!({"name": n}))},
    })
}

/// `/api/block/:hash/status`
pub fn block_status(b: &Value) -> Value {
    let best = b["stale"] != json!(true);
    json!({"in_best_chain": best, "height": b["height"], "next_best": if best { b["next"].clone() } else { Value::Null }})
}

/// `{confirmed, block_height, block_hash, block_time}` of a transaction.
pub fn tx_status(t: &Value) -> Value {
    let s = &t["status"];
    if s["confirmed"] == json!(true) {
        json!({"confirmed": true, "block_height": s["height"], "block_hash": s["hash"], "block_time": s["time"]})
    } else {
        json!({"confirmed": false})
    }
}

/// A transaction as in `/api/tx/:txid`.
pub fn tx(t: &Value) -> Value {
    let coinbase = t["coinbase"] == json!(true);
    let vin: Vec<Value> = t["inputs"].as_array().into_iter().flatten().map(|i| {
        if coinbase {
            return json!({"txid": "0".repeat(64), "vout": 4294967295u32, "prevout": null, "scriptsig": i["script"], "scriptsig_asm": "", "witness": [], "is_coinbase": true, "sequence": i["sequence"]});
        }
        json!({"txid": i["txid"], "vout": i["vout"], "prevout": {"scriptpubkey_address": i["address"], "scriptpubkey_type": i["type"], "value": i["value"]},
               "scriptsig": i["script"], "is_coinbase": false, "sequence": i["sequence"]})
    }).collect();
    let vout: Vec<Value> = t["outputs"].as_array().into_iter().flatten().map(|o| json!({"scriptpubkey": o["script"], "scriptpubkey_address": o["address"], "scriptpubkey_type": o["type"], "value": o["value"]})).collect();
    json!({"txid": t["txid"], "version": t["version"], "locktime": t["locktime"], "size": t["size"], "weight": t["weight"], "fee": t["fee"].as_i64().unwrap_or(0), "vin": vin, "vout": vout, "status": tx_status(t)})
}

/// `/api/address/:addr`: the chain figures come from the address index, the mempool figures are the net change of the unconfirmed transactions.
pub fn address(a: &Value) -> Value {
    let delta = a["pending"]["delta"].as_i64().unwrap_or(0);
    json!({
        "address": a["address"],
        "chain_stats": {"funded_txo_count": a["nReceived"], "funded_txo_sum": a["received"], "spent_txo_count": a["nSpent"], "spent_txo_sum": a["spent"], "tx_count": a["nTx"]},
        "mempool_stats": {"funded_txo_count": 0, "funded_txo_sum": delta.max(0), "spent_txo_count": 0, "spent_txo_sum": (-delta).max(0), "tx_count": a["pending"]["count"]},
    })
}

const ADDRESS_TXS: usize = 25;

impl Chain {
    /// `/api/address/:addr/txs`: the unconfirmed transactions, then the newest confirmed ones (25 at most per call, `after` is the txid to continue behind).
    pub async fn compat_address_txs(&self, addr: &str, after: Option<&str>) -> Res<Value> {
        let listing = self.address_txs(addr, None).await?;
        let rows = listing["txs"].as_array().cloned().unwrap_or_default();
        let start = after.and_then(|a| rows.iter().position(|r| r["txid"] == a)).map_or(0, |p| p + 1);
        let mut out = Vec::new();
        for r in rows.iter().skip(start).take(ADDRESS_TXS) {
            let txid = r["txid"].as_str().unwrap_or("");
            let hint = match r["height"].as_u64() {
                Some(h) => self.rpc_opt("getblockhash", json!([h])).await?.and_then(|v| v.as_str().map(String::from)),
                None => None,
            };
            if let Ok(t) = self.tx(txid, hint.as_deref()).await {
                out.push(tx(&t));
            }
        }
        Ok(Value::Array(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mempool_histogram_runs_from_the_highest_fee_rate() {
        let m = json!({"count": 3, "vsize": 700, "totalFees": 900, "histogram": [{"fee": 1, "vsize": 100, "count": 1}, {"fee": 5, "vsize": 600, "count": 2}]});
        assert_eq!(mempool(&m)["fee_histogram"], json!([[5, 600], [1, 100]]));
        assert_eq!(mempool(&m)["total_fee"], 900);
    }

    #[test]
    fn transaction_shape_follows_mempool_space() {
        let t = json!({"txid": "aa", "version": 2, "locktime": 0, "size": 200, "weight": 700, "fee": 123, "coinbase": false,
            "inputs": [{"txid": "bb", "vout": 1, "address": "x", "type": "witness_v0_keyhash", "value": 500, "sequence": 4294967293u32, "script": ""}],
            "outputs": [{"n": 0, "value": 377, "address": "y", "type": "witness_v0_keyhash", "script": "0014"}],
            "status": {"confirmed": true, "height": 7, "hash": "cc", "time": 99}});
        let c = tx(&t);
        assert_eq!(c["vin"][0]["prevout"]["value"], 500);
        assert_eq!(c["vin"][0]["prevout"]["scriptpubkey_address"], "x");
        assert_eq!(c["vout"][0]["scriptpubkey_address"], "y");
        assert_eq!(c["status"], json!({"confirmed": true, "block_height": 7, "block_hash": "cc", "block_time": 99}));
        assert_eq!(c["fee"], 123);
        let u = tx(&json!({"coinbase": false, "inputs": [], "outputs": [], "status": {"confirmed": false}}));
        assert_eq!(u["status"], json!({"confirmed": false}));
    }

    #[test]
    fn block_bits_are_a_number_and_stale_blocks_are_off_the_best_chain() {
        let b = json!({"hash": "h", "height": 5, "bits": "207fffff", "stale": true, "next": "n"});
        assert_eq!(block(&b)["bits"], 0x207fffffu32);
        assert_eq!(block_status(&b), json!({"in_best_chain": false, "height": 5, "next_best": null}));
    }

    #[test]
    fn address_figures_map_one_to_one() {
        let a = json!({"address": "a", "nReceived": 2, "received": 10, "nSpent": 1, "spent": 4, "nTx": 3, "pending": {"delta": -6, "count": 1}});
        let c = address(&a);
        assert_eq!(c["chain_stats"]["funded_txo_sum"], 10);
        assert_eq!(c["mempool_stats"]["spent_txo_sum"], 6);
        assert_eq!(c["mempool_stats"]["funded_txo_sum"], 0);
    }

    #[test]
    fn retarget_figures() {
        let d = json!({"epoch": {"progress": 0.5, "changePct": 3.0, "estTime": 1000, "remainingBlocks": 10, "startHeight": 2016, "blocksTotal": 2016, "blockTime": 60.0}});
        let r = difficulty_adjustment(&d, 400);
        assert_eq!(r["progressPercent"], 50.0);
        assert_eq!(r["nextRetargetHeight"], 4032);
        assert_eq!(r["remainingTime"], 600_000);
        assert_eq!(r["timeAvg"], 60_000.0);
    }
}
