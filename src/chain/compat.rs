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
        "extras": {"totalFees": b["totalFees"], "medianFee": b["medianFee"], "feeRange": b["feeRange"], "avgFee": b["avgFee"], "avgFeeRate": b["avgFee"], "reward": b["subsidy"].as_i64().zip(b["totalFees"].as_i64()).map(|(s, f)| s + f),
                    "virtualSize": b["weight"].as_u64().map(|w| w / 4),
                    "coinbaseAddress": b["coinbase"]["outputs"].get(0).map(|o| o["address"].clone()), "coinbaseSignatureAscii": b["coinbase"]["tag"],
                    "pool": b["pool"].as_str().map(|n| json!({"name": n, "slug": n}))},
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

/// A mempool.space period (`24h`, `3d`, `1w`, `1m`, `3m` ... `all`) as one of the ranges the history knows.
pub fn range_of(period: &str) -> &'static str {
    match period {
        "6h" => "6h",
        "24h" | "1d" => "1d",
        "3d" | "1w" | "7d" => "7d",
        "1m" | "30d" => "30d",
        _ => "all",
    }
}

/// `/api/address/:addr/utxo`
pub fn utxos(rows: &Value) -> Value {
    Value::Array(rows.as_array().into_iter().flatten().map(|r| json!({"txid": r["txid"], "vout": r["n"], "status": {"confirmed": true, "block_height": r["height"]}, "value": r["value"]})).collect())
}

/// `/api/v1/replacements`: one tree per replacement, the replaced transactions below it.
pub fn replacements(list: &Value) -> Value {
    let rate = |fee: &Value, vsize: &Value| match (fee.as_f64(), vsize.as_f64()) {
        (Some(f), Some(v)) if v > 0.0 => f / v,
        _ => 0.0,
    };
    Value::Array(list.as_array().into_iter().flatten().map(|r| {
        let full = r["signalled"] != json!(true);
        json!({
            "tx": {"txid": r["by"], "fee": r["byFee"], "vsize": r["byVsize"], "value": 0, "rate": rate(&r["byFee"], &r["byVsize"]), "fullRbf": full},
            "time": r["time"], "fullRbf": full,
            "replaces": [{"tx": {"txid": r["txid"], "fee": r["fee"], "vsize": r["vsize"], "value": 0, "rate": rate(&r["fee"], &r["vsize"]), "fullRbf": full}, "time": r["time"], "interval": 0, "fullRbf": full, "replaces": []}],
        })
    }).collect())
}

/// `/api/v1/mining/pools/:period`: the miner ranking, a pool, a coinbase tag or a payout address each.
pub fn pools(m: &Value) -> Value {
    let total = m["total"]["blocks"].as_u64().unwrap_or(0);
    let list: Vec<Value> = m["miners"].as_array().into_iter().flatten().enumerate().map(|(i, p)| {
        let blocks = p["blocks"].as_u64().unwrap_or(0);
        json!({"poolId": i + 1, "name": p["key"], "link": "", "blockCount": blocks, "rank": i + 1, "emptyBlocks": 0, "slug": p["key"], "share": if total > 0 { blocks as f64 / total as f64 } else { 0.0 }})
    }).collect();
    json!({"pools": list, "blockCount": total, "lastEstimatedHashrate": null})
}

/// `/api/v1/mining/hashrate/:period`: hash rate from the difficulty and the block interval of every bucket.
pub fn hashrate(g: &Value) -> Value {
    let pts = g["points"].as_array().cloned().unwrap_or_default();
    let rate = |p: &Value| {
        let (n, first, last, d) = (p["n"].as_f64().unwrap_or(0.0), p["first"].as_f64().unwrap_or(0.0), p["last"].as_f64().unwrap_or(0.0), p["difficulty"].as_f64().unwrap_or(0.0));
        (n > 1.0 && last > first).then(|| d * 4294967296.0 / ((last - first) / (n - 1.0)))
    };
    let hashrates: Vec<Value> = pts.iter().filter_map(|p| rate(p).map(|r| json!({"timestamp": p["t"], "avgHashrate": r}))).collect();
    let difficulty: Vec<Value> = pts.iter().map(|p| json!({"time": p["t"], "difficulty": p["difficulty"]})).collect();
    json!({"hashrates": hashrates, "difficulty": difficulty, "currentHashrate": hashrates.last().map(|h| h["avgHashrate"].clone()), "currentDifficulty": difficulty.last().map(|d| d["difficulty"].clone())})
}

/// `/api/address/:addr/txs/summary`
pub fn address_summary(txs: &Value) -> Value {
    Value::Array(txs.as_array().into_iter().flatten().map(|t| json!({"txid": t["txid"], "height": t["status"]["block_height"], "time": t["status"]["block_time"], "value": t["vout"].as_array().map_or(0, |o| o.iter().filter_map(|x| x["value"].as_i64()).sum::<i64>())})).collect())
}

/// `/api/v1/mining/blocks/fees/:period`
pub fn mining_fees(g: &Value) -> Value {
    Value::Array(g["points"].as_array().into_iter().flatten().map(|p| json!({"avgHeight": Value::Null, "timestamp": p["t"], "avgFees": p["fees"].as_f64().unwrap_or(0.0).round(), "USD": 0})).collect())
}

/// `/api/v1/mining/blocks/rewards/:period`
pub fn mining_rewards(g: &Value) -> Value {
    Value::Array(g["points"].as_array().into_iter().flatten().map(|p| json!({"avgHeight": Value::Null, "timestamp": p["t"], "avgRewards": (p["fees"].as_f64().unwrap_or(0.0) + p["subsidy"].as_f64().unwrap_or(0.0)).round(), "USD": 0})).collect())
}

/// `/api/v1/mining/blocks/sizes-weights/:period`
pub fn mining_sizes(g: &Value) -> Value {
    let pts = g["points"].as_array().cloned().unwrap_or_default();
    json!({
        "sizes": pts.iter().map(|p| json!({"avgHeight": Value::Null, "timestamp": p["t"], "avgSize": p["size"].as_f64().unwrap_or(0.0).round()})).collect::<Vec<_>>(),
        "weights": pts.iter().map(|p| json!({"avgHeight": Value::Null, "timestamp": p["t"], "avgWeight": p["weight"].as_f64().unwrap_or(0.0).round()})).collect::<Vec<_>>(),
    })
}

/// `/api/v1/statistics/:interval`: the mempool history, newest first.
pub fn statistics(g: &Value) -> Value {
    let mut rows: Vec<Value> = g["points"].as_array().into_iter().flatten().map(|p| {
        let vsize = p["vsize"].as_f64().unwrap_or(0.0);
        json!({"added": p["t"], "unconfirmed_transactions": p["count"].as_f64().unwrap_or(0.0).round(), "tx_per_second": 0, "vbytes_per_second": 0,
               "mempool_byte_weight": (vsize * 4.0).round(), "total_fee": p["fees"].as_f64().unwrap_or(0.0).round(), "vsize": vsize.round()})
    }).collect();
    rows.reverse();
    Value::Array(rows)
}

/// `/api/v1/block/:hash/summary` from the block map cells `[txid, weight, fee, flags, out]`.
pub fn block_summary(c: &Value) -> Value {
    Value::Array(c["cells"].as_array().into_iter().flatten().map(|x| {
        let vsize = (x[1].as_u64().unwrap_or(0) + 3) / 4;
        let fee = x[2].as_i64().unwrap_or(0);
        json!({"txid": x[0], "fee": fee, "vsize": vsize, "value": x[4], "rate": if vsize > 0 { fee as f64 / vsize as f64 } else { 0.0 }, "flags": x[3]})
    }).collect())
}

/// `/api/v1/mining/pool/:slug`
pub fn pool_detail(slug: &str, all: &Value, day: &Value, week: &Value) -> Option<Value> {
    let find = |m: &Value| m["miners"].as_array().into_iter().flatten().find(|p| p["key"] == slug).cloned();
    let a = find(all)?;
    let count = |m: &Value| find(m).map_or(0, |p| p["blocks"].as_u64().unwrap_or(0));
    let share = |m: &Value| { let t = m["total"]["blocks"].as_u64().unwrap_or(0); if t > 0 { count(m) as f64 / t as f64 } else { 0.0 } };
    Some(json!({
        "pool": {"id": 0, "name": slug, "link": "", "slug": slug, "addresses": a["address"].as_str().filter(|x| !x.is_empty()).map(|x| vec![x]).unwrap_or_default(), "regexes": []},
        "blockCount": {"all": count(all), "24h": count(day), "1w": count(week)},
        "blockShare": {"all": share(all), "24h": share(day), "1w": share(week)},
        "estimatedHashrate": Value::Null, "reportedHashrate": Value::Null, "totalReward": a["fees"].as_i64().unwrap_or(0) + a["subsidy"].as_i64().unwrap_or(0),
    }))
}

/// `/api/v1/mining/difficulty-adjustments`: `[time, height, difficulty, change factor]`, newest first.
pub fn difficulty_adjustments(h: &Value) -> Value {
    Value::Array(h.as_array().into_iter().flatten().map(|a| json!([a["time"], a["height"], a["difficulty"], a["changePct"].as_f64().map(|c| 1.0 + c / 100.0)])).collect())
}

/// `/api/v1/prices` (the one configured currency only, keyed by its code).
pub fn prices(f: &Value, now: u64) -> Value {
    match (f["currency"].as_str(), f["rate"].as_f64()) {
        (Some(c), Some(r)) => json!({"time": f["time"].as_u64().unwrap_or(now), c: r}),
        _ => json!({"time": now}),
    }
}

/// `/api/v1/validate-address/:addr` from the script the address stands for.
pub fn validate(addr: &str, script: Option<&[u8]>) -> Value {
    match script {
        Some(s) if s.len() >= 4 => {
            let version = if s[0] == 0 { 0 } else { s[0].saturating_sub(0x50) };
            json!({"isvalid": true, "address": addr, "scriptPubKey": hex::encode(s), "isscript": s.len() == 34 && version == 0, "iswitness": true, "witness_version": version, "witness_program": hex::encode(&s[2..])})
        }
        _ => json!({"isvalid": false}),
    }
}

/// `/api/v1/cpfp/:txid` from the package of an unconfirmed transaction.
pub fn cpfp(t: &Value) -> Value {
    let c = &t["mempool"]["cluster"];
    let list = |v: &Value| Value::Array(v.as_array().into_iter().flatten().map(|e| json!({"txid": e["txid"], "fee": e["fee"], "weight": e["vsize"].as_u64().unwrap_or(0) * 4})).collect());
    json!({"ancestors": list(&c["ancestors"]), "descendants": list(&c["descendants"]), "effectiveFeePerVsize": c["effectiveRate"]})
}

/// The sibling hashes (display byte order) of the leaf at `pos`, bottom up.
pub fn merkle_branch(ids: &[String], mut pos: usize) -> Vec<String> {
    use sha2::{Digest, Sha256};
    let rev = |h: &str| -> Vec<u8> { let mut b = hex::decode(h).unwrap_or_default(); b.reverse(); b };
    let mut level: Vec<Vec<u8>> = ids.iter().map(|i| rev(i)).collect();
    let mut out = Vec::new();
    while level.len() > 1 {
        if level.len() % 2 == 1 {
            level.push(level[level.len() - 1].clone());
        }
        let mut sib = level[pos ^ 1].clone();
        sib.reverse();
        out.push(hex::encode(sib));
        level = level.chunks(2).map(|p| Sha256::digest(Sha256::digest([p[0].as_slice(), p[1].as_slice()].concat())).to_vec()).collect();
        pos /= 2;
    }
    out
}

const ADDRESS_TXS: usize = 25;

impl Chain {
    /// `/api/block/:hash/header`: the 80 byte header, hex.
    pub async fn block_header_hex(&self, id: &str) -> Res<String> {
        let hash = self.block(id).await?["hash"].as_str().unwrap_or("").to_string();
        let v = self.rpc_opt("getblockheader", json!([hash, false])).await?.ok_or(DetailError::NotFound)?;
        v.as_str().map(String::from).ok_or(DetailError::NotFound)
    }

    /// `/api/block/:hash/txid/:index`
    pub async fn block_txid_at(&self, id: &str, index: usize) -> Res<String> {
        self.block_txids(id).await?.get(index).and_then(Value::as_str).map(String::from).ok_or(DetailError::NotFound)
    }

    /// `/api/tx/:txid/merkle-proof`: the sibling hashes from the transaction up to the merkle root of its block.
    pub async fn merkle_proof(&self, txid: &str) -> Res<Value> {
        let t = self.tx(txid, None).await?;
        let hash = t["status"]["hash"].as_str().ok_or(DetailError::NotFound)?.to_string();
        let ids = self.block_txids(&hash).await?;
        let ids: Vec<String> = ids.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        let pos = ids.iter().position(|i| i == txid).ok_or(DetailError::NotFound)?;
        Ok(json!({"block_height": t["status"]["height"], "merkle": merkle_branch(&ids, pos), "pos": pos}))
    }

    /// `/api/tx/:txid/merkleblock-proof`: the node's `gettxoutproof`, hex.
    pub async fn merkleblock_proof(&self, txid: &str) -> Res<String> {
        let v = self.rpc_opt("gettxoutproof", json!([[txid]])).await?.ok_or(DetailError::NotFound)?;
        v.as_str().map(String::from).ok_or(DetailError::NotFound)
    }

    /// `/api/txs/outspends`: `outspends` for several transactions, at most 50.
    pub async fn outspends_bulk(&self, txids: &[String]) -> Res<Value> {
        let mut out = Vec::new();
        for t in txids.iter().take(50) {
            out.push(self.outspends(t).await.unwrap_or(Value::Array(vec![])));
        }
        Ok(Value::Array(out))
    }

    /// `/api/v1/transaction-times`: when the mempool first saw each transaction, 0 for none.
    pub async fn transaction_times(&self, txids: &[String]) -> Value {
        let mut out = Vec::new();
        for t in txids.iter().take(50) {
            let e = self.rpc_opt("getmempoolentry", json!([t])).await.ok().flatten();
            out.push(e.and_then(|e| e["time"].as_u64()).unwrap_or(0));
        }
        json!(out)
    }

    /// `/api/v1/tx/:txid/rbf`: what this transaction replaced and what replaced it.
    pub async fn rbf_history(&self, txid: &str) -> Res<Value> {
        let t = self.tx(txid, None).await?;
        let by = t["replaced"]["by"].clone();
        let replaces: Vec<Value> = t["replaces"].as_array().cloned().unwrap_or_default();
        let node = |r: &Value| json!({"tx": {"txid": r["txid"], "fee": r["fee"], "vsize": r["vsize"], "value": 0, "rate": 0, "fullRbf": r["signalled"] != json!(true)}, "time": r["time"], "interval": 0, "fullRbf": r["signalled"] != json!(true), "replaces": []});
        Ok(json!({"replacements": if by.is_null() { Value::Null } else { json!({"tx": {"txid": by}, "time": t["replaced"]["time"], "fullRbf": t["replaced"]["signalled"] != json!(true), "replaces": [node(&t["replaced"])]}) },
                  "replaces": replaces.iter().filter_map(|r| r["txid"].as_str()).collect::<Vec<_>>()}))
    }

    /// `/api/v1/mining/reward-stats/:n`
    pub async fn reward_stats_n(&self, n: u32) -> Res<Value> {
        self.store_need()?;
        Ok(self.store_call(move |s| s.reward_stats(n.clamp(1, 10_000))).await?)
    }

    /// `/api/v1/mining/blocks/timestamp/:ts`
    pub async fn block_at_time_ts(&self, ts: i64) -> Res<Value> {
        self.store_need()?;
        self.store_call(move |s| s.block_at_time(ts)).await?.ok_or(DetailError::NotFound)
    }

    /// `/api/v1/mining/pool/:slug`
    pub async fn pool_page(&self, slug: &str) -> Res<Value> {
        let (all, day, week) = (self.mining("all").await?, self.mining("1d").await?, self.mining("7d").await?);
        pool_detail(slug, &all, &day, &week).ok_or(DetailError::NotFound)
    }

    /// `/api/v1/mining/pool/:slug/blocks[/:height]`
    pub async fn pool_blocks(&self, slug: &str, before: Option<u32>) -> Res<Value> {
        self.store_need()?;
        let key = slug.to_string();
        let rows = self.store_call(move |s| s.miner_blocks(&key, before, 10)).await?;
        Ok(Value::Array(rows.iter().map(|b| json!({"id": b["hash"], "height": b["height"], "timestamp": b["time"], "tx_count": b["nTx"], "size": b["size"], "weight": b["weight"], "extras": {"totalFees": b["totalFees"]}})).collect()))
    }

    /// `/api/v1/blocks-bulk/:min/:max`: up to 100 blocks, newest first.
    pub async fn blocks_bulk(&self, min: u32, max: Option<u32>) -> Vec<super::blocks::BlockInfo> {
        let tip = self.snapshot().c.tip.height;
        let hi = max.unwrap_or(tip).min(tip);
        let lo = min.max(hi.saturating_sub(99));
        futures_util::future::join_all((lo..=hi).rev().map(|h| self.block_info(h))).await.into_iter().filter_map(Result::ok).collect()
    }

    fn store_need(&self) -> Res<()> {
        if self.store.is_none() {
            return Err(DetailError::Bad("the history store is switched off"));
        }
        Ok(())
    }

    /// Transaction ids of a block, in block order.
    pub async fn block_txids(&self, id: &str) -> Res<Value> {
        let hash = self.block(id).await?["hash"].as_str().unwrap_or("").to_string();
        let b = self.rpc_opt("getblock", json!([hash, 1])).await?.ok_or(DetailError::Pruned)?;
        Ok(b["tx"].clone())
    }

    /// The block as the node serialises it, hex.
    pub async fn block_raw(&self, id: &str) -> Res<String> {
        let hash = self.block(id).await?["hash"].as_str().unwrap_or("").to_string();
        let v = self.rpc_opt("getblock", json!([hash, 0])).await?.ok_or(DetailError::Pruned)?;
        v.as_str().map(String::from).ok_or(DetailError::NotFound)
    }

    /// 25 transactions of a block from `start` (a multiple of 25), in the mempool.space shape.
    pub async fn compat_block_txs(&self, id: &str, start: usize) -> Res<Value> {
        let page = self.block_txs(id, start).await?;
        Ok(Value::Array(page["txs"].as_array().into_iter().flatten().map(tx).collect()))
    }

    /// Whether each output of a transaction is spent. The explorer sees spent or unspent, not the spending transaction.
    pub async fn outspends(&self, txid: &str) -> Res<Value> {
        let t = self.tx(txid, None).await?;
        let n = t["outputs"].as_array().map_or(0, |o| o.len());
        let mut out = Vec::new();
        for vout in 0..n {
            let unspent = !self.rpc_opt("gettxout", json!([txid, vout, true])).await?.is_none_or(|v| v.is_null());
            out.push(if unspent { json!({"spent": false}) } else { json!({"spent": true}) });
        }
        Ok(Value::Array(out))
    }

    /// `/api/mempool/txids`
    pub async fn mempool_txids(&self) -> Res<Value> {
        Ok(self.rpc("getrawmempool", json!([false])).await.map_err(DetailError::Node)?)
    }

    /// `/api/mempool/recent`: the ten newest transactions of the mempool.
    pub async fn mempool_recent(&self) -> Res<Value> {
        let pool = self.rpc("getrawmempool", json!([true])).await.map_err(DetailError::Node)?;
        let mut rows: Vec<(u64, Value)> = pool.as_object().into_iter().flatten().map(|(id, e)| {
            let fee = super::detail::lep(&e["fees"]["base"]).unwrap_or(0);
            (e["time"].as_u64().unwrap_or(0), json!({"txid": id, "fee": fee, "vsize": e["vsize"]}))
        }).collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(Value::Array(rows.into_iter().take(10).map(|r| r.1).collect()))
    }

    /// `/api/address/:addr/txs/chain` and `/txs/mempool`: only the confirmed or only the unconfirmed ones.
    pub async fn compat_address_split(&self, addr: &str, confirmed: bool, after: Option<&str>) -> Res<Value> {
        let all = self.compat_address_txs(addr, after).await?;
        Ok(Value::Array(all.as_array().into_iter().flatten().filter(|t| (t["status"]["confirmed"] == json!(true)) == confirmed).cloned().collect()))
    }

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

    #[test]
    fn periods_map_to_known_ranges() {
        assert_eq!((range_of("24h"), range_of("1w"), range_of("3m"), range_of("x")), ("1d", "7d", "all", "all"));
    }

    #[test]
    fn replacement_trees_and_pool_ranking() {
        let r = replacements(&json!([{"txid": "old", "fee": 100, "vsize": 50, "by": "new", "byFee": 400, "byVsize": 100, "signalled": false, "time": 5}]));
        assert_eq!((r[0]["tx"]["rate"].as_f64(), r[0]["fullRbf"].clone(), r[0]["replaces"][0]["tx"]["rate"].as_f64()), (Some(4.0), json!(true), Some(2.0)));
        let p = pools(&json!({"total": {"blocks": 4}, "miners": [{"key": "a", "blocks": 3}, {"key": "b", "blocks": 1}]}));
        assert_eq!((p["pools"][0]["share"].as_f64(), p["pools"][1]["rank"].clone()), (Some(0.75), json!(2)));
    }

    #[test]
    fn address_validation_reports_the_witness_program() {
        let mut script = vec![0u8, 20];
        script.extend([7u8; 20]);
        let v = validate("a", Some(&script));
        assert_eq!((v["isvalid"].clone(), v["witness_version"].clone(), v["isscript"].clone()), (json!(true), json!(0), json!(false)));
        assert_eq!(validate("a", None)["isvalid"], json!(false));
    }

    #[test]
    fn hash_rate_needs_two_blocks_in_a_bucket() {
        let g = json!({"points": [{"t": 1, "n": 1, "first": 5, "last": 5, "difficulty": 2.0}, {"t": 2, "n": 3, "first": 0, "last": 600, "difficulty": 2.0}]});
        let h = hashrate(&g);
        assert_eq!(h["hashrates"].as_array().unwrap().len(), 1);
        assert_eq!(h["currentHashrate"].as_f64(), Some(2.0 * 4294967296.0 / 300.0));
    }

    #[test]
    fn a_merkle_branch_hashes_up_to_the_root() {
        use sha2::{Digest, Sha256};
        let ids: Vec<String> = (1..=3u8).map(|n| hex::encode([n; 32])).collect();
        let branch = merkle_branch(&ids, 2);
        assert_eq!(branch.len(), 2);
        assert_eq!(branch[0], ids[2]);
        let dbl = |a: &[u8], b: &[u8]| Sha256::digest(Sha256::digest([a, b].concat())).to_vec();
        let leaf = |i: &str| { let mut v = hex::decode(i).unwrap(); v.reverse(); v };
        let left = dbl(&leaf(&ids[0]), &leaf(&ids[1]));
        let mut want = left.clone();
        want.reverse();
        assert_eq!(branch[1], hex::encode(want));
    }

    #[test]
    fn the_block_summary_derives_vsize_and_rate() {
        let c = json!({"cells": [["aa", 601, 1500, 2, 9000]]});
        let s = block_summary(&c);
        assert_eq!(s[0]["vsize"], 151);
        assert_eq!(s[0]["fee"], 1500);
        assert!((s[0]["rate"].as_f64().unwrap() - 1500.0 / 151.0).abs() < 1e-9);
    }
}
