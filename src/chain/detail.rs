//! Block, transaction and search lookups. Every call goes to the node, only the last few parsed blocks are kept.

use super::{BlockInfo, Chain};
use anyhow::{anyhow, Error};
use futures_util::future::join_all;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LEPTONS: f64 = 1e8;
/// Transactions per page of a block.
pub const TX_PAGE: usize = 25;
const CACHE_BLOCKS: usize = 3;
/// A transaction without a block hint is looked for in this many of the newest blocks (the node has no transaction index).
const SCAN_BLOCKS: usize = 10;
/// Outputs whose spent state is looked up for one transaction.
const SPENT_LOOKUPS: usize = 25;
/// Blocks per page of the block list.
pub const BLOCKS_PAGE: u32 = 15;
/// History rows per page of an address and unspent outputs listed for one.
pub const ADDR_PAGE: usize = 25;
const UTXO_LIMIT: usize = 100;
/// A checked address is not scanned again for this long; scans run one at a time with a pause between them (a scan reads the whole UTXO set).
const SCAN_CACHE: Duration = Duration::from_secs(60);
const SCAN_GAP: Duration = Duration::from_secs(2);
const SCAN_TIMEOUT: Duration = Duration::from_secs(300);
const SCAN_CACHE_MAX: usize = 64;

#[derive(Default)]
pub struct ScanState {
    last: Option<Instant>,
    cache: Vec<(String, Instant, Value)>,
}

/// How the index and the node's UTXO set relate for one address.
fn scan_verdict(node: (i64, u64, u64), index: (i64, i64, Option<u32>), complete: bool) -> &'static str {
    let ((node_balance, node_n, node_height), (index_balance, index_n, index_to)) = (node, index);
    if index_to.is_none_or(|t| t as u64 != node_height) {
        "behind"
    } else if node_balance == index_balance && node_n as i64 == index_n {
        "match"
    } else if !complete {
        "indexing"
    } else if node_balance > index_balance {
        "older"
    } else {
        "mismatch"
    }
}

#[derive(Debug)]
pub enum DetailError {
    Bad(&'static str),
    NotFound,
    Pruned,
    Node(Error),
}

impl From<Error> for DetailError {
    fn from(e: Error) -> Self {
        let m = e.to_string();
        if m.contains("pruned") {
            DetailError::Pruned
        } else if m.contains("\"code\":-5") || m.contains("\"code\":-8") {
            DetailError::NotFound
        } else {
            DetailError::Node(e)
        }
    }
}

type Res<T> = Result<T, DetailError>;

/// Largest transaction accepted for broadcast, in hex characters (the node's standard limit is 100 kB).
pub const BROADCAST_MAX: usize = 400_000;

pub enum BroadcastError {
    Off,
    Bad(&'static str),
    Rejected { code: i64, message: String },
    Node(Error),
}

pub fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hash_str(h: &Value) -> &str {
    h["hash"].as_str().unwrap_or("")
}

pub(super) fn lep(v: &Value) -> Option<i64> {
    v.as_f64().map(|x| (x * LEPTONS).round() as i64)
}

/// Printable text inside a coinbase script (pool tags), runs of at least four characters.
pub(super) fn ascii_tag(hex: &str) -> String {
    let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut run = String::new();
    for b in bytes {
        if (0x20..0x7f).contains(&b) {
            run.push(b as char);
        } else {
            if run.len() >= 4 {
                out.push(std::mem::take(&mut run));
            }
            run.clear();
        }
    }
    if run.len() >= 4 {
        out.push(run);
    }
    out.join(" ")
}

/// A post-quantum output (EIP-2): witness version 2 with a 40 byte program, that is `OP_2 PUSH40`. Core reports it as `witness_unknown`.
fn is_pq(script_pub_key: &Value) -> bool {
    script_pub_key["type"] == "witness_unknown" && script_pub_key["hex"].as_str().is_some_and(|h| h.len() == 84 && h.starts_with("5228"))
}

/// The two data outputs of a coinbase: `OP_RETURN aa21a9ed <32 bytes>` is the witness commitment, `OP_RETURN <height> <32 bytes>` the UTXO attestation.
fn coinbase_tag(script_pub_key: &Value) -> Option<&'static str> {
    if script_pub_key["type"] != "nulldata" {
        return None;
    }
    let b = hex::decode(script_pub_key["hex"].as_str()?).ok()?;
    if b.len() >= 38 && b[..6] == [0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed] {
        return Some("witness commitment");
    }
    let push = match *b.get(1)? {
        0x00 | 0x51..=0x60 => 1,
        n @ 1..=4 => 1 + n as usize,
        _ => return None,
    };
    (b[0] == 0x6a && b.len() >= 2 + push && b.get(1 + push) == Some(&0x20) && b.len() >= 1 + push + 33).then_some("utxo attestation")
}

/// Witness of a PQ spend (EIP-2, SLH-DSA-SHA2-128s): the signature of 7,856 bytes and the public key of 32 bytes.
const PQ_WITNESS: [usize; 2] = [7856, 32];

/// How an input is recognized as a PQ spend: by the script of the output it spends (what the consensus rules look at), else by the shape of its witness.
fn pq_input(input: &Value) -> Option<&'static str> {
    if is_pq(&input["prevout"]["scriptPubKey"]) {
        Some("script")
    } else if witness_sizes(input) == PQ_WITNESS {
        Some("signature")
    } else {
        None
    }
}

fn witness_sizes(input: &Value) -> Vec<usize> {
    input["txinwitness"].as_array().map(|w| w.iter().map(|x| x.as_str().map_or(0, |s| s.len() / 2)).collect()).unwrap_or_default()
}

/// PQ outputs created, PQ outputs spent and the witness bytes of those spends, for a transaction as the node reports it.
pub(super) fn pq_counts(t: &Value) -> (u64, u64, u64) {
    let outs = t["vout"].as_array().map_or(0, |a| a.iter().filter(|o| is_pq(&o["scriptPubKey"])).count() as u64);
    let (mut spends, mut bytes) = (0u64, 0u64);
    for i in t["vin"].as_array().into_iter().flatten() {
        if pq_input(i).is_some() {
            spends += 1;
            bytes += witness_sizes(i).iter().sum::<usize>() as u64;
        }
    }
    (outs, spends, bytes)
}

const PREVIEW_ITEMS: usize = 8;
const PREVIEW_HEX: usize = 192;

/// The witness stack as hex, each item cut to a preview so a PQ signature does not bloat the page.
fn witness_preview(input: &Value) -> Vec<String> {
    input["txinwitness"].as_array().into_iter().flatten().take(PREVIEW_ITEMS)
        .map(|w| w.as_str().unwrap_or("").chars().take(PREVIEW_HEX).collect()).collect()
}

const CELL_LIMIT: usize = 6000;
const F_RBF: u32 = 1;
const F_VER_SHIFT: u32 = 1;
const F_TYPES: [(&str, u32); 8] = [("pubkey", 3), ("multisig", 4), ("pubkeyhash", 5), ("scripthash", 6), ("witness_v0_keyhash", 7), ("witness_v0_scripthash", 8), ("witness_v1_taproot", 9), ("nulldata", 10)];
const F_PQ: u32 = 11;
const F_CONSOLIDATION: u32 = 12;
const F_BATCH: u32 = 13;

/// The feature bits of a transaction for the block map: RBF signal, version, script types, PQ, consolidation and batch payment.
fn cell_flags(t: &Value) -> u32 {
    let vin = t["vin"].as_array().map(Vec::as_slice).unwrap_or_default();
    let vout = t["vout"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut f = 0u32;
    if vin.iter().any(|i| i["sequence"].as_u64().is_some_and(|s| s < 0xffff_fffe)) {
        f |= F_RBF;
    }
    f |= (t["version"].as_u64().filter(|v| (1..=3).contains(v)).unwrap_or(0) as u32) << F_VER_SHIFT;
    let kinds = vout.iter().map(|o| &o["scriptPubKey"]).chain(vin.iter().map(|i| &i["prevout"]["scriptPubKey"]));
    for sp in kinds {
        if let Some(ty) = sp["type"].as_str() {
            if let Some((_, bit)) = F_TYPES.iter().find(|(n, _)| *n == ty) {
                f |= 1 << bit;
            }
        }
    }
    if pq_counts(t).0 + pq_counts(t).1 > 0 {
        f |= 1 << F_PQ;
    }
    if vin.len() >= 3 && vout.len() == 1 {
        f |= 1 << F_CONSOLIDATION;
    }
    if vout.len() >= 3 && vin.len() <= 2 {
        f |= 1 << F_BATCH;
    }
    f
}

/// A transaction as the node reports it (verbosity 2 or 3), with amounts in leptons.
fn tx_json(t: &Value) -> Value {
    let vsize = t["vsize"].as_u64().unwrap_or(0);
    let mut all_known = true;
    let mut total_in = 0i64;
    let inputs: Vec<Value> = t["vin"].as_array().map(|a| a.iter().map(|i| {
        if i.get("coinbase").is_some() {
            return json!({"coinbase": true, "script": i["coinbase"], "sequence": i["sequence"]});
        }
        let sp = &i["prevout"]["scriptPubKey"];
        let value = lep(&i["prevout"]["value"]);
        match value {
            Some(v) => total_in += v,
            None => all_known = false,
        }
        let sizes = witness_sizes(i);
        json!({"txid": i["txid"], "vout": i["vout"], "value": value, "address": sp["address"], "type": sp["type"], "sequence": i["sequence"], "pq": pq_input(i).is_some(), "pqBy": pq_input(i),
               "witness": sizes.len(), "witnessSizes": sizes, "witnessBytes": sizes.iter().sum::<usize>(), "script": i["scriptSig"]["hex"],
               "witnessHex": witness_preview(i), "prevScript": sp["hex"], "prevAsm": sp["asm"]})
    }).collect()).unwrap_or_default();
    let is_coinbase = t["vin"].get(0).is_some_and(|i| i.get("coinbase").is_some());
    let outputs: Vec<Value> = t["vout"].as_array().map(|a| a.iter().map(|o| {
        let sp = &o["scriptPubKey"];
        json!({"n": o["n"], "value": lep(&o["value"]), "address": sp["address"], "type": sp["type"], "script": sp["hex"], "asm": sp["asm"], "pq": is_pq(sp), "tag": if is_coinbase { coinbase_tag(sp) } else { None }})
    }).collect()).unwrap_or_default();
    let total_out: i64 = outputs.iter().filter_map(|o| o["value"].as_i64()).sum();
    let fee = if is_coinbase { None } else { lep(&t["fee"]).or(if all_known { Some(total_in - total_out) } else { None }) };
    let (pq_out, pq_in, pq_bytes) = pq_counts(t);
    json!({
        "pq": if pq_out + pq_in > 0 { json!({"outputs": pq_out, "spends": pq_in, "witnessBytes": pq_bytes}) } else { Value::Null },
        "txid": t["txid"], "wtxid": t["hash"], "version": t["version"], "locktime": t["locktime"], "size": t["size"], "vsize": vsize, "weight": t["weight"],
        "coinbase": is_coinbase, "fee": fee, "feeRate": fee.filter(|_| vsize > 0).map(|f| f as f64 / vsize as f64),
        "totalOut": total_out, "inputs": inputs, "outputs": outputs,
    })
}

impl Chain {
    /// A node call whose "not found" answer is a value, every other error stays an error.
    pub(super) async fn rpc_opt(&self, method: &str, params: Value) -> Res<Option<Value>> {
        match self.rpc(method, params).await {
            Ok(v) => Ok(Some(v)),
            Err(e) => match DetailError::from(e) {
                DetailError::NotFound => Ok(None),
                other => Err(other),
            },
        }
    }

    /// A block hash from a height or a hash.
    async fn resolve(&self, id: &str) -> Res<String> {
        if is_hash(id) {
            return Ok(id.to_ascii_lowercase());
        }
        if !id.is_empty() && id.len() <= 9 && id.bytes().all(|b| b.is_ascii_digit()) {
            let height: u32 = id.parse().map_err(|_| DetailError::NotFound)?;
            let v = self.rpc_opt("getblockhash", json!([height])).await?.ok_or(DetailError::NotFound)?;
            return v.as_str().map(String::from).ok_or(DetailError::NotFound);
        }
        Err(DetailError::Bad("a block is addressed by its height or its 64 character hash"))
    }

    /// The parsed block with prevouts, from the cache or the node.
    async fn block_data(&self, hash: &str) -> Res<Arc<Value>> {
        if let Some(v) = self.cache.lock().unwrap().iter().find(|(h, _)| h == hash).map(|(_, v)| v.clone()) {
            return Ok(v);
        }
        let v = match self.rpc_opt("getblock", json!([hash, 3])).await {
            Err(DetailError::Node(_)) => self.rpc_opt("getblock", json!([hash, 2])).await?,
            r => r?,
        };
        let v = Arc::new(v.ok_or(DetailError::NotFound)?);
        let mut c = self.cache.lock().unwrap();
        c.retain(|(h, _)| h != hash);
        c.push((hash.to_string(), v.clone()));
        while c.len() > CACHE_BLOCKS {
            c.remove(0);
        }
        Ok(v)
    }

    /// Header, statistics and coinbase of a block. A block the node has pruned still shows its header.
    pub async fn block(&self, id: &str) -> Res<Value> {
        let hash = self.resolve(id).await?;
        let h = self.rpc_opt("getblockheader", json!([hash, true])).await?.ok_or(DetailError::NotFound)?;
        let data = match self.block_data(&hash).await {
            Ok(d) => Some(d),
            Err(DetailError::Pruned) | Err(DetailError::NotFound) => None,
            Err(e) => return Err(e),
        };
        let stats = match data {
            Some(_) => {
                let fields = json!(["totalfee", "subsidy", "avgfeerate", "feerate_percentiles", "total_size", "total_weight", "txs"]);
                self.rpc("getblockstats", json!([hash, fields])).await.ok()
            }
            None => None,
        };
        let p = stats.as_ref().and_then(|s| s["feerate_percentiles"].as_array().cloned()).unwrap_or_default();
        let at = |i: usize| p.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let coinbase = data.as_ref().and_then(|d| d["tx"].get(0)).map(|t| {
            let mut v = tx_json(t);
            v["tag"] = json!(ascii_tag(t["vin"][0]["coinbase"].as_str().unwrap_or("")));
            v
        });
        let pq = data.as_ref().map(|d| d["tx"].as_array().into_iter().flatten().map(pq_counts).fold((0, 0, 0), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2))).filter(|c| c.0 + c.1 > 0);
        let weight = stats.as_ref().and_then(|s| s["total_weight"].as_u64()).or_else(|| data.as_ref().and_then(|d| d["weight"].as_u64()));
        let kept = match (&data, h["height"].as_u64()) {
            (None, Some(height)) if self.store.is_some() => self.store_call(move |s| s.block_row(height as u32)).await.ok().flatten(),
            _ => None,
        };
        if let Some(k) = kept {
            let w = k["weight"].as_u64();
            return Ok(json!({
                "pruned": true, "fromHistory": true, "stale": h["confirmations"].as_i64().map(|c| c < 0), "pool": self.pools.name_of(hash_str(&h)), "hash": h["hash"], "height": h["height"], "prev": h["previousblockhash"], "next": h["nextblockhash"], "time": h["time"], "medianTime": h["mediantime"],
                "version": h["version"], "versionHex": h["versionHex"], "bits": h["bits"], "nonce": h["nonce"], "difficulty": h["difficulty"], "merkleRoot": h["merkleroot"],
                "confirmations": h["confirmations"], "nTx": k["nTx"], "size": k["size"], "weight": k["weight"], "fill": w.map(|w| w as f64 / (super::model::BLOCK_WEIGHT + 8_000) as f64),
                "totalFees": k["totalFees"], "subsidy": k["subsidy"], "avgFee": Value::Null, "medianFee": k["medianFee"], "feeRange": k["feeRange"],
                "coinbase": json!({"tag": k["tag"], "outputs": []}),
                "pq": if k["pqOutputs"].as_u64().unwrap_or(0) + k["pqSpends"].as_u64().unwrap_or(0) > 0 { json!({"outputs": k["pqOutputs"], "spends": k["pqSpends"], "witnessBytes": Value::Null}) } else { Value::Null },
            }));
        }
        Ok(json!({
            "pruned": data.is_none(), "stale": h["confirmations"].as_i64().map(|c| c < 0), "pool": self.pools.name_of(hash_str(&h)), "hash": h["hash"], "height": h["height"], "prev": h["previousblockhash"], "next": h["nextblockhash"], "time": h["time"], "medianTime": h["mediantime"],
            "version": h["version"], "versionHex": h["versionHex"], "bits": h["bits"], "nonce": h["nonce"], "difficulty": h["difficulty"], "merkleRoot": h["merkleroot"],
            "confirmations": h["confirmations"], "nTx": h["nTx"],
            "size": stats.as_ref().and_then(|s| s["total_size"].as_u64()), "strippedSize": data.as_ref().map(|d| d["strippedsize"].clone()),
            "weight": weight, "fill": weight.map(|w| w as f64 / (super::model::BLOCK_WEIGHT + 8_000) as f64),
            "totalFees": stats.as_ref().map(|s| s["totalfee"].clone()), "subsidy": stats.as_ref().map(|s| s["subsidy"].clone()),
            "avgFee": stats.as_ref().map(|s| s["avgfeerate"].clone()), "medianFee": stats.as_ref().map(|_| at(2)), "feeRange": stats.as_ref().map(|_| json!([at(0), at(4)])),
            "coinbase": coinbase,
            "pq": pq.map(|c| json!({"outputs": c.0, "spends": c.1, "witnessBytes": c.2})),
        }))
    }

    /// `BLOCKS_PAGE` blocks ending at `from`, newest first; a block the node has pruned is left out.
    pub async fn blocks_from(&self, from: u32) -> Vec<BlockInfo> {
        let from = from.min(self.snapshot().c.tip.height);
        let low = from.saturating_sub(BLOCKS_PAGE - 1);
        join_all((low..=from).rev().map(|h| self.block_info(h))).await.into_iter().filter_map(Result::ok).collect()
    }

    /// The transactions of a block as map cells `[txid, weight, fee, flags, total out]`, the heaviest first and capped, the coinbase left out.
    pub async fn block_cells(&self, id: &str) -> Res<Value> {
        let hash = self.resolve(id).await?;
        let d = self.block_data(&hash).await?;
        let txs = d["tx"].as_array().ok_or(DetailError::NotFound)?;
        let mut cells: Vec<(u64, Value)> = txs.iter().filter(|t| t["vin"].get(0).is_some_and(|i| i.get("coinbase").is_none())).map(|t| {
            let out: i64 = t["vout"].as_array().into_iter().flatten().filter_map(|o| lep(&o["value"])).sum();
            let fee = lep(&t["fee"]).or_else(|| {
                let inn: Option<i64> = t["vin"].as_array()?.iter().map(|i| lep(&i["prevout"]["value"])).sum();
                inn.map(|v| v - out)
            }).unwrap_or(0);
            let w = t["weight"].as_u64().unwrap_or(0);
            (w, json!([t["txid"], w, fee, cell_flags(t), out]))
        }).collect();
        let total = cells.len();
        cells.sort_by_key(|c| std::cmp::Reverse(c.0));
        cells.truncate(CELL_LIMIT);
        Ok(json!({"hash": hash, "total": total, "cells": cells.into_iter().map(|c| c.1).collect::<Vec<_>>()}))
    }

    /// One page of the transactions of a block.
    pub async fn block_txs(&self, id: &str, start: usize) -> Res<Value> {
        let hash = self.resolve(id).await?;
        let d = self.block_data(&hash).await?;
        let txs = d["tx"].as_array().ok_or(DetailError::NotFound)?;
        let page: Vec<Value> = txs.iter().skip(start).take(TX_PAGE).map(tx_json).collect();
        Ok(json!({"hash": hash, "total": txs.len(), "start": start, "page": TX_PAGE, "txs": page}))
    }

    /// Submits a signed transaction to the node and returns its txid. The node decides; its refusal comes back with the node's code and reason.
    pub async fn broadcast(&self, hex: &str) -> Result<String, BroadcastError> {
        if !self.cfg.broadcast {
            return Err(BroadcastError::Off);
        }
        if hex.is_empty() || hex.len() > BROADCAST_MAX || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BroadcastError::Bad("expected a transaction as hex"));
        }
        match self.rpc("sendrawtransaction", json!([hex])).await {
            Ok(v) => v.as_str().map(String::from).ok_or(BroadcastError::Bad("the node returned no transaction id")),
            Err(e) => match node_refusal(&e.to_string()) {
                Some((code, message)) => Err(BroadcastError::Rejected { code, message }),
                None => Err(BroadcastError::Node(e)),
            },
        }
    }

    /// A transaction from the mempool, from the node's own index, from the block named by `hint`, or from the newest blocks.
    pub async fn tx(&self, txid: &str, hint: Option<&str>) -> Res<Value> {
        if !is_hash(txid) {
            return Err(DetailError::Bad("a transaction is addressed by its 64 character id"));
        }
        let txid = txid.to_ascii_lowercase();
        let mut raw = self.rpc_opt("getrawtransaction", json!([txid, 2])).await?;
        let mut block = raw.as_ref().and_then(|r| r["blockhash"].as_str()).map(String::from);
        if raw.is_none() {
            let indexed = match (hint.filter(|h| is_hash(h)), self.store.is_some()) {
                (None, true) => {
                    let id = txid.clone();
                    match self.store_call(move |s| s.tx_height(&id)).await.ok().flatten() {
                        Some(height) => self.resolve(&height.to_string()).await.ok(),
                        None => None,
                    }
                }
                _ => None,
            };
            let tries: Vec<String> = match (hint.filter(|h| is_hash(h)), indexed) {
                (Some(h), _) => vec![h.to_ascii_lowercase()],
                (None, Some(h)) => vec![h],
                (None, None) => self.snapshot().c.recent.iter().rev().take(SCAN_BLOCKS).map(|b| b.hash.clone()).collect(),
            };
            for h in tries {
                if let Some(r) = self.rpc_opt("getrawtransaction", json!([txid, 2, h])).await? {
                    block = Some(h);
                    raw = Some(r);
                    break;
                }
            }
        }
        let Some(raw) = raw else {
            let id = txid.clone();
            return match self.store.is_some().then(|| self.store_call(move |s| s.replaced_of(&id))) {
                Some(f) => match f.await.ok().flatten() {
                    Some(r) => Ok(json!({"txid": txid, "replaced": r})),
                    None => Err(DetailError::NotFound),
                },
                None => Err(DetailError::NotFound),
            };
        };
        let mut v = tx_json(&raw);
        v["hex"] = raw["hex"].clone();

        let lookups = v["outputs"].as_array().map_or(0, |o| o.len()).min(SPENT_LOOKUPS);
        let (raw_ref, id_ref) = (&raw, &txid);
        let spent = join_all((0..lookups).map(|n| async move {
            if raw_ref["vout"][n]["scriptPubKey"]["type"] == "nulldata" {
                return None;
            }
            self.rpc("gettxout", json!([id_ref, n, true])).await.ok().map(|r| r.is_null())
        })).await;
        for (n, s) in spent.into_iter().enumerate() {
            v["outputs"][n]["spent"] = json!(s);
        }

        if v["pq"]["spends"].as_u64().unwrap_or(0) > 0 && !self.pq_active(self.snapshot().c.tip.height) {
            // before activation the node's policy refuses such spends; a block can still hold them
            v["flags"] = json!(["pq-spend-before-activation"]);
        }
        match block {
            Some(bh) => {
                let h = self.rpc_opt("getblockheader", json!([bh, true])).await?.ok_or(DetailError::NotFound)?;
                v["status"] = json!({"confirmed": true, "height": h["height"], "hash": h["hash"], "time": h["time"], "confirmations": h["confirmations"]});
            }
            None => {
                v["status"] = json!({"confirmed": false});
                if let Ok(e) = self.rpc("getmempoolentry", json!([txid])).await {
                    if v["fee"].is_null() {
                        v["fee"] = json!(lep(&e["fees"]["base"]));
                    }
                    if v["feeRate"].is_null() {
                        if let (Some(f), Some(vs)) = (v["fee"].as_i64(), v["vsize"].as_u64().filter(|x| *x > 0)) {
                            v["feeRate"] = json!(f as f64 / vs as f64);
                        }
                    }
                    let cluster = self.cluster(&txid, &e, v["fee"].as_i64(), v["vsize"].as_u64()).await;
                    v["mempool"] = json!({
                        "cluster": cluster,
                        "firstSeen": e["time"], "height": e["height"], "replaceable": super::pending::signals_rbf(&raw, &e), "depends": e["depends"], "spentBy": e["spentby"],
                        "ancestors": {"count": e["ancestorcount"], "size": e["ancestorsize"], "fees": lep(&e["fees"]["ancestor"])},
                        "descendants": {"count": e["descendantcount"], "size": e["descendantsize"], "fees": lep(&e["fees"]["descendant"])},
                    });
                }
            }
        }
        if self.store.is_some() {
            let id = txid.clone();
            let list = self.store_call(move |s| s.replaces(&id)).await.unwrap_or_default();
            if !list.is_empty() {
                v["replaces"] = json!(list);
            }
        }
        Ok(v)
    }

    /// The package around an unconfirmed transaction: its ancestors and descendants and the fee rate it is mined at (approximate).
    /// A parent is lifted to the rate of its descendant package, a child is held back by its ancestor package.
    async fn cluster(&self, txid: &str, entry: &Value, fee: Option<i64>, vsize: Option<u64>) -> Value {
        let list = |v: Value| -> Vec<Value> {
            let mut out: Vec<Value> = v
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, e)| {
                    let (f, vs) = (lep(&e["fees"]["base"]).unwrap_or(0), e["vsize"].as_u64().unwrap_or(0));
                    json!({"txid": id, "fee": f, "vsize": vs, "rate": if vs > 0 { f as f64 / vs as f64 } else { 0.0 }})
                })
                .collect();
            out.sort_by(|a, b| b["rate"].as_f64().partial_cmp(&a["rate"].as_f64()).unwrap_or(std::cmp::Ordering::Equal).then(a["txid"].as_str().cmp(&b["txid"].as_str())));
            out.truncate(25);
            out
        };
        let (anc, desc) = (entry["ancestorcount"].as_u64().unwrap_or(1), entry["descendantcount"].as_u64().unwrap_or(1));
        let (a, d) = if anc > 1 || desc > 1 {
            tokio::join!(
                async { if anc > 1 { self.rpc("getmempoolancestors", json!([txid, true])).await.ok() } else { None } },
                async { if desc > 1 { self.rpc("getmempooldescendants", json!([txid, true])).await.ok() } else { None } }
            )
        } else {
            (None, None)
        };
        let rate_of = |f: Option<i64>, s: Option<u64>| match (f, s) {
            (Some(f), Some(s)) if s > 0 => Some(f as f64 / s as f64),
            _ => None,
        };
        let own = rate_of(fee, vsize);
        let anc_rate = rate_of(lep(&entry["fees"]["ancestor"]), entry["ancestorsize"].as_u64());
        let desc_rate = rate_of(lep(&entry["fees"]["descendant"]), entry["descendantsize"].as_u64());
        let mut effective = own;
        if desc > 1 {
            effective = effective.zip(desc_rate).map(|(o, d)| o.max(d)).or(effective);
        }
        if anc > 1 {
            effective = effective.zip(anc_rate).map(|(e, a)| e.min(a)).or(effective);
        }
        json!({"ancestors": a.map(list).unwrap_or_default(), "descendants": d.map(list).unwrap_or_default(), "ownRate": own, "ancestorRate": anc_rate, "descendantRate": desc_rate, "effectiveRate": effective})
    }

    pub async fn difficulty_history(&self) -> Value {
        json!(self.store_call(|s| s.adjustments(super::blocks::EPOCH_BLOCKS, 60)).await.unwrap_or_default())
    }

    /// The newest replaced transactions.
    pub async fn replaced(&self) -> Value {
        json!(self.store_call(|s| s.replaced_list(100)).await.unwrap_or_default())
    }

    /// The address as the index knows it. The index covers the blocks the node still has, so the figures are those of that window.
    fn address_key(&self, addr: &str) -> Res<String> {
        if self.store.is_none() || !self.cfg.index_addresses {
            return Err(DetailError::Bad("the address index is switched off"));
        }
        let t = addr.trim();
        if crate::addr::is_legacy(t) {
            return Ok(t.to_string());
        }
        let a = t.to_ascii_lowercase();
        if a.len() > 100 || crate::addr::script_for_address(&a, self.hrp).is_err() {
            return Err(DetailError::Bad("not a valid address of this network"));
        }
        Ok(a)
    }

    pub async fn address(&self, addr: &str) -> Res<Value> {
        let a = self.address_key(addr)?;
        let key = a.clone();
        let mut v = self.store_call(move |s| s.address(&key)).await?;
        let st = self.index_state();
        v["pending"] = self.pending_for(&a);
        v["address"] = json!(a);
        v["index"] = json!({"from": st.low, "to": st.high, "target": st.target, "tip": st.tip, "percent": st.percent(), "complete": st.complete()});
        Ok(v)
    }

    /// Compares the indexed balance with the node's UTXO set (`scantxoutset`). The index only knows the retained blocks, so a node figure above the index
    /// is normal for old outputs ("older"); a node figure below it is not ("mismatch").
    pub async fn address_check(&self, addr: &str) -> Res<Value> {
        let a = self.address_key(addr)?;
        let mut st = self.scan.lock().await;
        st.cache.retain(|(_, t, _)| t.elapsed() < SCAN_CACHE);
        if let Some((_, _, v)) = st.cache.iter().find(|(k, _, _)| *k == a) {
            return Ok(v.clone());
        }
        if let Some(l) = st.last {
            tokio::time::sleep(SCAN_GAP.saturating_sub(l.elapsed())).await;
        }
        let key = a.clone();
        let idx = self.store_call(move |s| s.address(&key)).await?;
        let state = self.index_state();
        let params = json!(["start", [format!("addr({a})")]]);
        let res = tokio::time::timeout(SCAN_TIMEOUT, self.node.call("scantxoutset", params)).await.map_err(|_| DetailError::Node(anyhow!("scantxoutset timed out")))?;
        st.last = Some(Instant::now());
        let res = res?;
        let node = (lep(&res["total_amount"]).unwrap_or(0), res["unspents"].as_array().map_or(0, |u| u.len() as u64), res["height"].as_u64().unwrap_or(0));
        let index = (idx["balance"].as_i64().unwrap_or(0), idx["nUtxo"].as_i64().unwrap_or(0), state.high);
        let verdict = scan_verdict(node, index, state.complete());
        let mut unspents: Vec<Value> = res["unspents"].as_array().into_iter().flatten().filter_map(|u| Some(json!({"txid": u["txid"], "n": u["vout"], "value": lep(&u["amount"])?, "height": u["height"]}))).collect();
        unspents.sort_by_key(|u| std::cmp::Reverse(u["height"].as_u64().unwrap_or(0)));
        unspents.truncate(UTXO_LIMIT);
        let v = json!({"verdict": verdict, "node": {"balance": node.0, "nUtxo": node.1, "height": node.2}, "index": {"balance": index.0, "nUtxo": index.1, "to": index.2, "from": state.low},
                       "difference": node.0 - index.0, "unspents": unspents});
        if st.cache.len() >= SCAN_CACHE_MAX {
            st.cache.remove(0);
        }
        st.cache.push((a, Instant::now(), v.clone()));
        Ok(v)
    }

    pub async fn address_txs(&self, addr: &str, after: Option<(u32, u32)>) -> Res<Value> {
        let a = self.address_key(addr)?;
        let (txs, more) = self.store_call(move |s| s.address_txs(&a, after, ADDR_PAGE)).await?;
        Ok(json!({"txs": txs, "more": more}))
    }

    pub async fn address_utxos(&self, addr: &str) -> Res<Value> {
        let a = self.address_key(addr)?;
        Ok(json!(self.store_call(move |s| s.address_utxos(&a, UTXO_LIMIT)).await?))
    }

    /// PQ activity of the newest blocks, `{height: [outputs, spends]}`, for the marks on the blocks strip.
    /// Branches the node knows besides the active chain, and the blocks the history saw replaced.
    pub async fn chain_tips(&self) -> Value {
        let mut forks: Vec<Value> = self.rpc("getchaintips", json!([])).await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        forks.retain(|t| t["status"] != "active" && t["branchlen"].as_u64().unwrap_or(0) > 0);
        forks.sort_by_key(|t| std::cmp::Reverse(t["height"].as_u64().unwrap_or(0)));
        forks.truncate(12);
        let mut tips = Vec::new();
        for t in forks {
            let (height, len) = (t["height"].as_u64().unwrap_or(0), t["branchlen"].as_u64().unwrap_or(0));
            let hdr = self.rpc("getblockheader", json!([t["hash"], true])).await.ok();
            tips.push(json!({"hash": t["hash"], "height": height, "branchLen": len, "forkHeight": height.saturating_sub(len), "status": t["status"],
                "time": hdr.as_ref().map(|h| h["time"].clone()), "nTx": hdr.as_ref().map(|h| h["nTx"].clone())}));
        }
        let stale = if self.store.is_some() { self.store_call(|s| s.stale(50)).await.unwrap_or_default() } else { Vec::new() };
        json!({"tips": tips, "stale": stale})
    }

    pub async fn pq_blocks(&self, from: u32) -> Value {
        let rows = self.store_call(move |s| s.pq_blocks(from)).await.unwrap_or_default();
        Value::Object(rows.into_iter().map(|(h, o, sp)| (h.to_string(), json!([o, sp]))).collect())
    }

    /// What a search term is: a block (height or hash), a transaction, an address, or nothing the explorer knows.
    pub async fn search(&self, q: &str) -> Res<Value> {
        let q = q.trim();
        if q.is_empty() || q.len() > 100 {
            return Ok(json!({"type": "none"}));
        }
        if q.len() <= 9 && q.bytes().all(|b| b.is_ascii_digit()) {
            let height: u32 = q.parse().map_err(|_| DetailError::Bad("bad height"))?;
            return Ok(if height <= self.snapshot().c.tip.height { json!({"type": "block", "id": height.to_string()}) } else { json!({"type": "none", "reason": "above the tip"}) });
        }
        if is_hash(q) {
            let id = q.to_ascii_lowercase();
            if self.rpc_opt("getblockheader", json!([id])).await?.is_some() {
                return Ok(json!({"type": "block", "id": id}));
            }
            return Ok(match self.tx(&id, None).await {
                Ok(t) => json!({"type": "tx", "id": id, "block": t["status"]["hash"]}),
                Err(DetailError::NotFound) => json!({"type": "none"}),
                Err(e) => return Err(e),
            });
        }
        if crate::addr::is_legacy(q) {
            return Ok(json!({"type": "address", "id": q}));
        }
        let lower = q.to_ascii_lowercase();
        if ["be1", "tbe1", "rbe1"].iter().any(|p| lower.starts_with(p)) && q.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Ok(json!({"type": "address", "id": lower}));
        }
        Ok(json!({"type": "none"}))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn coinbase_data_outputs_are_tagged() {
        let o = |h: &str| json!({"type": "nulldata", "hex": h});
        let wc = format!("6a24aa21a9ed{}", "00".repeat(32));
        assert_eq!(coinbase_tag(&o(&wc)), Some("witness commitment"));
        assert_eq!(coinbase_tag(&o(&format!("6a03a1860120{}", "11".repeat(32)))), Some("utxo attestation"));
        assert_eq!(coinbase_tag(&o(&format!("6a5520{}", "11".repeat(32)))), Some("utxo attestation"));
        assert_eq!(coinbase_tag(&o("6a0401020304")), None);
        assert_eq!(coinbase_tag(&json!({"type": "witness_v0_keyhash", "hex": "0014"})), None);
    }
    use super::*;
    use crate::config::Config;
    use crate::rpc::NodeRpc;
    use axum::routing::post;
    use axum::Json;

    const BLOCK: &str = "bb00000000000000000000000000000000000000000000000000000000000007";
    const CB: &str = "cc00000000000000000000000000000000000000000000000000000000000001";
    const PAY: &str = "dd00000000000000000000000000000000000000000000000000000000000002";
    const MEM: &str = "ee00000000000000000000000000000000000000000000000000000000000003";

    fn not_found() -> Value {
        json!({"code": -5, "message": "No such mempool or blockchain transaction"})
    }

    fn tx_pay() -> Value {
        json!({"txid": PAY, "hash": PAY, "version": 2, "locktime": 0, "size": 200, "vsize": 150, "weight": 600, "fee": 0.00001500, "hex": "0200",
               "vin": [{"txid": CB, "vout": 0, "sequence": 4294967293u64, "txinwitness": ["aa", "bb"], "scriptSig": {"hex": ""}, "prevout": {"value": 1.0, "scriptPubKey": {"address": "tbe1qsender", "type": "witness_v0_keyhash"}}}],
               "vout": [{"value": 0.7, "n": 0, "scriptPubKey": {"address": "tbe1qone", "type": "witness_v0_keyhash", "hex": "0014aa"}},
                        {"value": 0.29998500, "n": 1, "scriptPubKey": {"address": "tbe1qtwo", "type": "witness_v0_keyhash", "hex": "0014bb"}},
                        {"value": 0.0, "n": 2, "scriptPubKey": {"type": "nulldata", "hex": "6a00"}}]})
    }

    fn answer(method: &str, params: &Value) -> Result<Value, Value> {
        let blockhash = |i: usize| params[i].as_str() == Some(BLOCK);
        match method {
            "getblockhash" if params[0] == 7 => Ok(json!(BLOCK)),
            "getblockhash" => Err(json!({"code": -8, "message": "Block height out of range"})),
            "getblockheader" if blockhash(0) => Ok(json!({"hash": BLOCK, "height": 7, "previousblockhash": "00", "time": 1_700_000_000u64, "mediantime": 1_699_999_000u64, "version": 536870912, "versionHex": "20000000",
                "bits": "1d7fffff", "nonce": 5, "difficulty": 1.0, "merkleroot": "ab", "confirmations": 3, "nTx": 2})),
            "getblockheader" => Err(not_found()),
            "getblock" if blockhash(0) => Ok(json!({"hash": BLOCK, "strippedsize": 400, "weight": 1600, "tx": [
                {"txid": CB, "hash": CB, "version": 2, "locktime": 0, "size": 100, "vsize": 90, "weight": 360,
                 "vin": [{"coinbase": "03070000546869732069732061207461672100", "sequence": 4294967295u64}],
                 "vout": [{"value": 5.0, "n": 0, "scriptPubKey": {"address": "tbe1qminer", "type": "witness_v0_keyhash", "hex": "0014cc"}}]},
                tx_pay()]})),
            "getblock" => Err(json!({"code": -1, "message": "Block not available (pruned data)"})),
            "getblockstats" => Ok(json!({"totalfee": 1500, "subsidy": 500_000_000, "avgfeerate": 10, "feerate_percentiles": [1.0, 5.0, 10.0, 12.0, 15.0], "total_size": 300, "total_weight": 1200, "txs": 2})),
            "getrawtransaction" if params[0] == MEM && params.get(2).is_none() => Ok({let mut t = tx_pay(); t["txid"] = json!(MEM); t}),
            "getrawtransaction" if params[0] == PAY && blockhash(2) => Ok({let mut t = tx_pay(); t["blockhash"] = json!(BLOCK); t}),
            "getrawtransaction" => Err(not_found()),
            "gettxout" => Ok(if params[1] == 0 { Value::Null } else { json!({"value": 0.3}) }),
            "getmempoolentry" if params[0] == MEM => Ok(json!({"time": 1_700_000_100u64, "height": 6, "bip125-replaceable": true, "depends": [CB], "spentby": [],
                "ancestorcount": 2, "ancestorsize": 300, "descendantcount": 1, "descendantsize": 150, "fees": {"base": 0.000015, "ancestor": 0.00003, "descendant": 0.000015}})),
            _ => Err(not_found()),
        }
    }

    async fn chain() -> Arc<Chain> {
        let app = axum::Router::new().route("/", post(|Json(req): Json<Value>| async move {
            let r = answer(req["method"].as_str().unwrap(), &req["params"]);
            Json(match r { Ok(v) => json!({"result": v, "error": null, "id": req["id"]}), Err(e) => json!({"result": null, "error": e, "id": req["id"]}) })
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let cfg: Config = toml::from_str(&format!("[service]\nmode = \"mempool\"\n[node]\nrpc_url = \"{url}\"\nauth = \"u:p\"\n[pool]\nnetwork = \"regtest\"\n")).unwrap();
        Chain::new(&cfg, NodeRpc::new(&url, "u:p").unwrap(), None)
    }

    #[test]
    fn coinbase_text_keeps_printable_runs() {
        assert_eq!(ascii_tag("03070000546869732069732061207461672100"), "This is a tag!");
        assert_eq!(ascii_tag("0102ff"), "");
    }

    #[test]
    fn amounts_are_leptons_and_the_fee_comes_from_the_node_or_the_prevouts() {
        let v = tx_json(&tx_pay());
        assert_eq!((v["fee"].as_i64(), v["totalOut"].as_i64(), v["feeRate"].as_f64()), (Some(1500), Some(99_998_500), Some(10.0)));
        let mut no_fee = tx_pay();
        no_fee.as_object_mut().unwrap().remove("fee");
        assert_eq!(tx_json(&no_fee)["fee"].as_i64(), Some(1500));
        assert_eq!(v["inputs"][0]["witness"], 2);
    }

    #[tokio::test]
    async fn a_block_by_height_or_hash_with_its_coinbase() {
        let c = chain().await;
        for id in ["7", BLOCK] {
            let b = c.block(id).await.ok().unwrap();
            assert_eq!((b["height"].clone(), b["pruned"].clone(), b["totalFees"].clone(), b["medianFee"].clone()), (json!(7), json!(false), json!(1500), json!(10.0)));
            assert_eq!(b["coinbase"]["tag"], "This is a tag!");
            assert_eq!(b["coinbase"]["outputs"][0]["address"], "tbe1qminer");
        }
        assert!(matches!(c.block("8").await, Err(DetailError::NotFound)));
        assert!(matches!(c.block("tip").await, Err(DetailError::Bad(_))));
    }

    #[tokio::test]
    async fn block_cells_carry_weight_fee_and_feature_flags() {
        let c = chain().await;
        let v = c.block_cells("7").await.unwrap();
        assert_eq!(v["total"], 1);
        let cell = &v["cells"][0];
        assert_eq!(cell[0], PAY);
        assert_eq!(cell[1], 600);
        assert_eq!(cell[2], 1500);
        let f = cell[3].as_u64().unwrap();
        assert_eq!(f & 1, 1);
        assert_eq!((f >> 1) & 3, 2);
        assert_ne!(f & (1 << 7), 0);
        assert_ne!(f & (1 << 10), 0);
        assert_ne!(f & (1 << F_BATCH), 0);
    }

    #[tokio::test]
    async fn block_transactions_come_in_pages_from_one_cached_block() {
        let c = chain().await;
        let p = c.block_txs("7", 0).await.ok().unwrap();
        assert_eq!((p["total"].clone(), p["txs"].as_array().unwrap().len()), (json!(2), 2));
        assert_eq!(p["txs"][1]["txid"], PAY);
        assert_eq!(c.block_txs("7", 1).await.ok().unwrap()["txs"].as_array().unwrap().len(), 1);
        assert_eq!(c.cache.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_mempool_transaction_with_its_relations_and_spent_flags() {
        let c = chain().await;
        let t = c.tx(MEM, None).await.ok().unwrap();
        assert_eq!(t["status"]["confirmed"], false);
        assert_eq!((t["mempool"]["ancestors"]["count"].clone(), t["mempool"]["replaceable"].clone()), (json!(2), json!(true)));
        assert_eq!((t["outputs"][0]["spent"].clone(), t["outputs"][1]["spent"].clone(), t["outputs"][2]["spent"].clone()), (json!(true), json!(false), Value::Null));
    }

    #[tokio::test]
    async fn a_confirmed_transaction_is_found_by_hint_and_by_scanning() {
        let c = chain().await;
        let t = c.tx(PAY, Some(BLOCK)).await.ok().unwrap();
        assert_eq!((t["status"]["confirmed"].clone(), t["status"]["height"].clone(), t["status"]["confirmations"].clone()), (json!(true), json!(7), json!(3)));
        assert!(matches!(c.tx(PAY, None).await, Err(DetailError::NotFound)));
        assert!(matches!(c.tx("zz", None).await, Err(DetailError::Bad(_))));
    }

    #[tokio::test]
    async fn search_tells_blocks_transactions_and_addresses_apart() {
        let c = chain().await;
        assert_eq!(c.search(BLOCK).await.ok().unwrap(), json!({"type": "block", "id": BLOCK}));
        assert_eq!(c.search(MEM).await.ok().unwrap()["type"], "tx");
        assert_eq!(c.search("TBE1QABC").await.ok().unwrap(), json!({"type": "address", "id": "tbe1qabc"}));
        assert_eq!(c.search("hello").await.ok().unwrap()["type"], "none");
        assert_eq!(c.search("5").await.ok().unwrap()["type"], "none");
    }

    #[test]
    fn post_quantum_outputs_and_spends_are_recognized() {
        let pq_script = format!("5228{}", "ab".repeat(40));
        let t = json!({"txid": PAY, "vsize": 2200, "weight": 8800, "fee": 0.0001,
            "vin": [{"txid": CB, "vout": 0, "txinwitness": ["aa".repeat(7856), "bb".repeat(32)], "scriptSig": {"hex": ""}, "prevout": {"value": 1.0, "scriptPubKey": {"type": "witness_unknown", "hex": pq_script, "address": "tbe1zpq"}}}],
            "vout": [{"value": 0.9999, "n": 0, "scriptPubKey": {"type": "witness_unknown", "hex": pq_script, "address": "tbe1zpq"}},
                     {"value": 0.0, "n": 1, "scriptPubKey": {"type": "witness_unknown", "hex": "5110ab", "address": "tbe1sother"}}]});
        let v = tx_json(&t);
        assert_eq!((v["pq"]["outputs"].clone(), v["pq"]["spends"].clone(), v["pq"]["witnessBytes"].clone()), (json!(1), json!(1), json!(7856 + 32)));
        assert_eq!((v["outputs"][0]["pq"].clone(), v["outputs"][1]["pq"].clone(), v["inputs"][0]["pq"].clone()), (json!(true), json!(false), json!(true)));
        assert_eq!(v["inputs"][0]["witnessSizes"], json!([7856, 32]));
        // an ordinary transaction carries no PQ summary
        assert!(tx_json(&tx_pay())["pq"].is_null());
    }

    #[test]
    fn the_scan_verdict_tells_old_outputs_from_a_wrong_index() {
        // (balance, outputs, height) of the node against (balance, outputs, indexed up to) of the index
        assert_eq!(scan_verdict((500, 2, 90), (500, 2, Some(90)), true), "match");
        assert_eq!(scan_verdict((700, 3, 90), (500, 2, Some(90)), true), "older");
        assert_eq!(scan_verdict((300, 1, 90), (500, 2, Some(90)), true), "mismatch");
        assert_eq!(scan_verdict((700, 3, 90), (500, 2, Some(90)), false), "indexing");
        assert_eq!(scan_verdict((500, 2, 91), (500, 2, Some(90)), true), "behind");
        assert_eq!(scan_verdict((0, 0, 91), (0, 0, None), true), "behind");
    }

    #[test]
    fn a_pq_spend_is_recognized_by_its_script_or_by_the_shape_of_its_witness() {
        let sig = "ab".repeat(7856);
        let key = "cd".repeat(32);
        let pq_script = json!({"type": "witness_unknown", "hex": format!("5228{}", "00".repeat(40))});
        let by_script = json!({"prevout": {"scriptPubKey": pq_script}, "txinwitness": ["aa"]});
        let by_shape = json!({"txinwitness": [sig.clone(), key.clone()]});
        let plain = json!({"prevout": {"scriptPubKey": {"type": "witness_v0_keyhash"}}, "txinwitness": [sig, "cd"]});
        assert_eq!((pq_input(&by_script), pq_input(&by_shape), pq_input(&plain)), (Some("script"), Some("signature"), None));
        let t = json!({"vin": [by_script, by_shape, plain], "vout": []});
        assert_eq!(pq_counts(&t), (0, 2, 7856 + 32 + 1));
    }

    #[tokio::test]
    async fn pq_activation_needs_the_published_height_and_the_confirmation_depth() {
        let c = chain().await;
        assert!(!c.pq_active(1_000_000));
    }
}


/// The `{"code":..,"message":..}` of a node error text as `method: {..}`; transport errors carry none.
fn node_refusal(text: &str) -> Option<(i64, String)> {
    let v: Value = serde_json::from_str(text.split_once(": ")?.1).ok()?;
    Some((v["code"].as_i64()?, v["message"].as_str()?.to_string()))
}

#[cfg(test)]
mod broadcast_tests {
    use super::node_refusal;

    #[test]
    fn node_errors_split_into_code_and_message() {
        let r = node_refusal(r#"sendrawtransaction: {"code":-25,"message":"Missing inputs"}"#).unwrap();
        assert_eq!(r, (-25, "Missing inputs".to_string()));
        assert!(node_refusal("sendrawtransaction: HTTP 500, unparsable body: x").is_none());
        assert!(node_refusal("connection refused").is_none());
    }
}
