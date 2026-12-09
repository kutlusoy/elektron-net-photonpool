//! SQLite store of the explorer: the block history (kept for good) and the transaction and address index (kept for the retained blocks only).
//! One connection behind a mutex; every call is short and runs on a blocking thread.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::sync::Mutex;

/// Everything one block adds to the store.
#[derive(Default, Debug, PartialEq)]
pub struct BlockRows {
    pub height: u32,
    pub hash: String,
    pub prev: String,
    pub next: Option<String>,
    pub time: u64,
    pub size: u64,
    pub weight: u64,
    pub n_tx: u64,
    pub fees: i64,
    pub subsidy: i64,
    pub median: f64,
    pub low: f64,
    pub high: f64,
    pub tag: String,
    /// Address of the largest coinbase output.
    pub cb_addr: String,
    pub difficulty: f64,
    pub pq_out: u64,
    pub pq_spends: u64,
    /// (txid, position)
    pub txs: Vec<(String, u32)>,
    /// (txid, n, address, value)
    pub outs: Vec<(String, u32, String, i64)>,
    /// (spent txid, spent n, spending txid, address, value)
    pub ins: Vec<(String, u32, String, String, i64)>,
    /// (address, position, txid, net change of the address in this transaction)
    pub addr_tx: Vec<(String, u32, String, i64)>,
}

/// A transaction the mempool dropped because another one took its inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct Replaced {
    pub txid: String,
    pub by: String,
    pub time: i64,
    pub fee: i64,
    pub vsize: u64,
    pub by_fee: i64,
    pub by_vsize: u64,
    pub signalled: bool,
}

pub struct Store {
    db: Mutex<Connection>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS blocks(height INTEGER PRIMARY KEY, hash TEXT NOT NULL, time INTEGER NOT NULL, size INTEGER, weight INTEGER, ntx INTEGER, fees INTEGER, subsidy INTEGER,
  median REAL, low REAL, high REAL, tag TEXT, difficulty REAL, pq_out INTEGER, pq_spends INTEGER, indexed INTEGER NOT NULL, cb_addr TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS stale(hash TEXT PRIMARY KEY, height INTEGER NOT NULL, time INTEGER NOT NULL, ntx INTEGER, fees INTEGER, tag TEXT, cb_addr TEXT, seen INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS replaced(txid TEXT PRIMARY KEY, by TEXT NOT NULL, time INTEGER NOT NULL, fee INTEGER, vsize INTEGER, by_fee INTEGER, by_vsize INTEGER, signalled INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS replaced_by ON replaced(by);
CREATE INDEX IF NOT EXISTS replaced_time ON replaced(time);
CREATE TABLE IF NOT EXISTS pool_attr(hash TEXT PRIMARY KEY, name TEXT NOT NULL, time INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS blocks_t ON blocks(time);
CREATE TABLE IF NOT EXISTS mempool_stats(time INTEGER PRIMARY KEY, count INTEGER NOT NULL, vsize INTEGER NOT NULL, fees INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS txs(txid TEXT PRIMARY KEY, height INTEGER NOT NULL, pos INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS txs_h ON txs(height);
CREATE TABLE IF NOT EXISTS outs(txid TEXT NOT NULL, n INTEGER NOT NULL, addr TEXT NOT NULL, value INTEGER NOT NULL, height INTEGER NOT NULL, PRIMARY KEY(txid, n)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS outs_a ON outs(addr);
CREATE INDEX IF NOT EXISTS outs_h ON outs(height);
CREATE TABLE IF NOT EXISTS ins(prev_txid TEXT NOT NULL, prev_n INTEGER NOT NULL, txid TEXT NOT NULL, addr TEXT NOT NULL, value INTEGER NOT NULL, height INTEGER NOT NULL, PRIMARY KEY(prev_txid, prev_n)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS ins_a ON ins(addr);
CREATE INDEX IF NOT EXISTS ins_h ON ins(height);
CREATE TABLE IF NOT EXISTS addr_tx(addr TEXT NOT NULL, height INTEGER NOT NULL, pos INTEGER NOT NULL, txid TEXT NOT NULL, delta INTEGER NOT NULL, PRIMARY KEY(addr, height, pos)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS atx_h ON addr_tx(height);
";

impl Store {
    pub fn open(path: &str) -> Result<Store> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;")?;
        db.execute_batch(SCHEMA)?;
        let has: i64 = db.query_row("SELECT COUNT(*) FROM pragma_table_info('blocks') WHERE name = 'cb_addr'", [], |r| r.get(0))?;
        if has == 0 {
            db.execute_batch("ALTER TABLE blocks ADD COLUMN cb_addr TEXT NOT NULL DEFAULT ''")?;
        }
        Ok(Store { db: Mutex::new(db) })
    }

    /// Replaces the rows of one height, so an interrupted or repeated run never doubles anything.
    pub fn put(&self, b: &BlockRows) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        delete_height(&tx, b.height)?;
        tx.execute(
            "INSERT OR REPLACE INTO blocks(height, hash, time, size, weight, ntx, fees, subsidy, median, low, high, tag, difficulty, pq_out, pq_spends, indexed, cb_addr) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1,?)",
            params![b.height, b.hash, b.time as i64, b.size as i64, b.weight as i64, b.n_tx as i64, b.fees, b.subsidy, b.median, b.low, b.high, b.tag, b.difficulty, b.pq_out as i64, b.pq_spends as i64, b.cb_addr],
        )?;
        {
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO txs VALUES(?,?,?)")?;
            for (id, pos) in &b.txs {
                q.execute(params![id, b.height, pos])?;
            }
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO outs VALUES(?,?,?,?,?)")?;
            for (id, n, a, v) in &b.outs {
                q.execute(params![id, n, a, v, b.height])?;
            }
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO ins VALUES(?,?,?,?,?,?)")?;
            for (p, n, id, a, v) in &b.ins {
                q.execute(params![p, n, id, a, v, b.height])?;
            }
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO addr_tx VALUES(?,?,?,?,?)")?;
            for (a, pos, id, d) in &b.addr_tx {
                q.execute(params![a, b.height, pos, id, d])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Lowest and highest indexed height; the indexed heights are one run without gaps.
    pub fn range(&self) -> Result<Option<(u32, u32)>> {
        let db = self.db.lock().unwrap();
        let r: (Option<u32>, Option<u32>) = db.query_row("SELECT MIN(height), MAX(height) FROM blocks WHERE indexed = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(r.0.zip(r.1))
    }

    pub fn hash_at(&self, height: u32) -> Result<Option<String>> {
        Ok(self.db.lock().unwrap().query_row("SELECT hash FROM blocks WHERE height = ?", [height], |r| r.get(0)).optional()?)
    }

    /// Removes every row from `height` upwards (a reorg replaced these blocks).
    pub fn delete_from(&self, height: u32) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("INSERT OR REPLACE INTO stale(hash, height, time, ntx, fees, tag, cb_addr, seen) SELECT hash, height, time, ntx, fees, tag, cb_addr, CAST(strftime('%s', 'now') AS INTEGER) FROM blocks WHERE height >= ?", [height])?;
        for t in ["blocks", "txs", "outs", "ins", "addr_tx"] {
            tx.execute(&format!("DELETE FROM {t} WHERE height >= ?"), [height])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Drops the transaction and address rows of blocks the node no longer has. The block history stays.
    pub fn prune(&self, below: u32) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for t in ["txs", "outs", "ins", "addr_tx"] {
            tx.execute(&format!("DELETE FROM {t} WHERE height < ?"), [below])?;
        }
        tx.execute("UPDATE blocks SET indexed = 0 WHERE height < ?", [below])?;
        tx.commit()?;
        Ok(())
    }

    /// Wipes the index and the history (the chain under it changed in a way the store cannot follow).
    pub fn clear(&self) -> Result<()> {
        self.delete_from(0)
    }

    pub fn tx_height(&self, txid: &str) -> Result<Option<u32>> {
        Ok(self.db.lock().unwrap().query_row("SELECT height FROM txs WHERE txid = ?", [txid], |r| r.get(0)).optional()?)
    }

    /// The stored key figures of a block, as the block page shows them for a block the node has pruned.
    pub fn block_row(&self, height: u32) -> Result<Option<Value>> {
        let db = self.db.lock().unwrap();
        let row = db
            .query_row("SELECT size, weight, ntx, fees, subsidy, median, low, high, tag, pq_out, pq_spends FROM blocks WHERE height = ?", [height], |r| {
                let int = |i: usize| r.get::<usize, i64>(i);
                let (size, weight, n_tx, fees, subsidy, pq_out, pq_spends) = (int(0)?, int(1)?, int(2)?, int(3)?, int(4)?, int(9)?, int(10)?);
                let (median, low, high) = (r.get::<usize, f64>(5)?, r.get::<usize, f64>(6)?, r.get::<usize, f64>(7)?);
                let tag: String = r.get(8)?;
                Ok(json!({"size": size, "weight": weight, "nTx": n_tx, "totalFees": fees, "subsidy": subsidy, "medianFee": median, "feeRange": [low, high], "tag": tag, "pqOutputs": pq_out, "pqSpends": pq_spends}))
            })
            .optional()?;
        Ok(row)
    }

    pub fn address(&self, addr: &str) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let (received, n_out): (i64, i64) = db.query_row("SELECT COALESCE(SUM(value), 0), COUNT(*) FROM outs WHERE addr = ?", [addr], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let (spent, n_in): (i64, i64) = db.query_row("SELECT COALESCE(SUM(value), 0), COUNT(*) FROM ins WHERE addr = ?", [addr], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let (balance, n_utxo): (i64, i64) = db.query_row(
            "SELECT COALESCE(SUM(value), 0), COUNT(*) FROM outs o WHERE o.addr = ?1 AND NOT EXISTS (SELECT 1 FROM ins i WHERE i.prev_txid = o.txid AND i.prev_n = o.n)",
            [addr],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let n_tx: i64 = db.query_row("SELECT COUNT(*) FROM addr_tx WHERE addr = ?", [addr], |r| r.get(0))?;
        Ok(json!({"received": received, "nReceived": n_out, "spent": spent, "nSpent": n_in, "balance": balance, "nUtxo": n_utxo, "nTx": n_tx}))
    }

    /// One page of the history, newest first. `after` is the (height, position) of the last row of the page before.
    pub fn address_txs(&self, addr: &str, after: Option<(u32, u32)>, page: usize) -> Result<(Vec<Value>, bool)> {
        let db = self.db.lock().unwrap();
        let (h, p) = after.unwrap_or((u32::MAX, u32::MAX));
        let mut q = db.prepare_cached(
            "SELECT a.txid, a.height, a.pos, a.delta, b.time FROM addr_tx a LEFT JOIN blocks b ON b.height = a.height WHERE a.addr = ?1 AND (a.height, a.pos) < (?2, ?3) ORDER BY a.height DESC, a.pos DESC LIMIT ?4",
        )?;
        let mut rows: Vec<Value> = q
            .query_map(params![addr, h, p, page as i64 + 1], |r| {
                let txid: String = r.get(0)?;
                let (height, pos, delta): (i64, i64, i64) = (r.get(1)?, r.get(2)?, r.get(3)?);
                let time: Option<i64> = r.get(4)?;
                Ok(json!({"txid": txid, "height": height, "pos": pos, "delta": delta, "time": time}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let more = rows.len() > page;
        rows.truncate(page);
        Ok((rows, more))
    }

    pub fn address_utxos(&self, addr: &str, limit: usize) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached(
            "SELECT o.txid, o.n, o.value, o.height FROM outs o WHERE o.addr = ?1 AND NOT EXISTS (SELECT 1 FROM ins i WHERE i.prev_txid = o.txid AND i.prev_n = o.n) ORDER BY o.height DESC, o.txid LIMIT ?2",
        )?;
        let rows = q
            .query_map(params![addr, limit as i64], |r| {
                let txid: String = r.get(0)?;
                let (n, value, height): (i64, i64, i64) = (r.get(1)?, r.get(2)?, r.get(3)?);
                Ok(json!({"txid": txid, "n": n, "value": value, "height": height}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Blocks from `from` up that hold PQ outputs or spends: (height, outputs, spends).
    pub fn pq_blocks(&self, from: u32) -> Result<Vec<(u32, i64, i64)>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT height, pq_out, pq_spends FROM blocks WHERE height >= ? AND pq_out + pq_spends > 0 ORDER BY height")?;
        let rows = q.query_map([from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn put_mempool(&self, time: i64, count: u64, vsize: u64, fees: i64, keep_from: i64) -> Result<()> {
        let db = self.db.lock().unwrap();
        db.execute("INSERT OR REPLACE INTO mempool_stats VALUES(?,?,?,?)", params![time, count as i64, vsize as i64, fees])?;
        db.execute("DELETE FROM mempool_stats WHERE time < ?", [keep_from])?;
        Ok(())
    }

    /// Time of the oldest block in the history.
    pub fn first_time(&self) -> Result<Option<i64>> {
        Ok(self.db.lock().unwrap().query_row("SELECT MIN(time) FROM blocks", [], |r| r.get(0))?)
    }

    /// The blocks since `from` in buckets of `step` seconds: one value set per bucket, the client derives hash rate and the like from it.
    pub fn graph(&self, from: i64, step: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached(
            "SELECT (time - ?1) / ?2, COUNT(*), AVG(difficulty), AVG(weight), AVG(fees), AVG(ntx), AVG(size), SUM(pq_out), SUM(pq_spends), MIN(time), MAX(time), AVG(subsidy) FROM blocks WHERE time >= ?1 GROUP BY 1 ORDER BY 1",
        )?;
        let rows = q
            .query_map(params![from, step], |r| {
                let b: i64 = r.get(0)?;
                let n: i64 = r.get(1)?;
                let (difficulty, weight, fees, txs, size): (f64, f64, f64, f64, f64) = (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?);
                let (pq_out, pq_spends, first, last): (i64, i64, i64, i64) = (r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?);
                let subsidy: f64 = r.get::<_, Option<f64>>(11)?.unwrap_or(0.0);
                Ok(json!({"t": from + b * step, "subsidy": subsidy, "n": n, "difficulty": difficulty, "weight": weight, "fees": fees, "txs": txs, "size": size, "pqOutputs": pq_out, "pqSpends": pq_spends, "first": first, "last": last}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn mempool_graph(&self, from: i64, step: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT (time - ?1) / ?2, AVG(count), AVG(vsize), AVG(fees), MAX(count) FROM mempool_stats WHERE time >= ?1 GROUP BY 1 ORDER BY 1")?;
        let rows = q
            .query_map(params![from, step], |r| {
                let b: i64 = r.get(0)?;
                let (count, vsize, fees, peak): (f64, f64, f64, i64) = (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
                Ok(json!({"t": from + b * step, "count": count, "vsize": vsize, "fees": fees, "peak": peak}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Blocks since `from` per miner: the coinbase tag when there is one, else the coinbase address.
    pub fn miners(&self, from: i64) -> Result<(Value, Vec<Value>)> {
        let db = self.db.lock().unwrap();
        let (n, first, last, difficulty, fees): (i64, Option<i64>, Option<i64>, Option<f64>, Option<i64>) =
            db.query_row("SELECT COUNT(*), MIN(time), MAX(time), AVG(difficulty), SUM(fees) FROM blocks WHERE time >= ?", [from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        let total = json!({"blocks": n, "first": first, "last": last, "difficulty": difficulty.unwrap_or(0.0), "fees": fees.unwrap_or(0)});
        let mut q = db.prepare_cached(
            "SELECT CASE WHEN p.name IS NOT NULL THEN p.name WHEN b.tag != '' THEN b.tag ELSE b.cb_addr END AS k,
                    CASE WHEN p.name IS NOT NULL THEN 'pool' WHEN b.tag != '' THEN 'tag' WHEN b.cb_addr != '' THEN 'address' ELSE 'unknown' END,
                    COUNT(*), SUM(b.fees), SUM(b.subsidy), MAX(b.height), MAX(b.cb_addr)
             FROM blocks b LEFT JOIN pool_attr p ON p.hash = b.hash WHERE b.time >= ? GROUP BY k ORDER BY COUNT(*) DESC, MAX(b.height) DESC LIMIT 50",
        )?;
        let rows = q
            .query_map([from], |r| {
                let (key, kind): (String, String) = (r.get(0)?, r.get(1)?);
                let (blocks, fees, subsidy, last_height): (i64, i64, i64, i64) = (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
                let addr: String = r.get(6)?;
                Ok(json!({"key": key, "kind": kind, "blocks": blocks, "fees": fees, "subsidy": subsidy, "lastHeight": last_height, "address": addr}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok((total, rows))
    }

    /// Heights, rewards, fees and transaction count over the newest `n` blocks.
    pub fn reward_stats(&self, n: u32) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let (lo, hi, reward, fees, txs): (Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>) = db.query_row(
            "SELECT MIN(height), MAX(height), SUM(subsidy + fees), SUM(fees), SUM(ntx) FROM (SELECT * FROM blocks ORDER BY height DESC LIMIT ?)", [n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        Ok(json!({"startBlock": lo, "endBlock": hi, "totalReward": reward.unwrap_or(0), "totalFee": fees.unwrap_or(0), "totalTx": txs.unwrap_or(0)}))
    }

    /// The newest block at or before `ts`.
    pub fn block_at_time(&self, ts: i64) -> Result<Option<Value>> {
        let db = self.db.lock().unwrap();
        let row = db.query_row("SELECT height, hash, time FROM blocks WHERE time <= ? ORDER BY time DESC LIMIT 1", [ts], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)));
        match row {
            Ok((h, hash, t)) => Ok(Some(json!({"height": h, "hash": hash, "timestamp": t}))),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Blocks of one miner key (pool name, coinbase tag or address as `miners` names it), newest first, below `before` when given.
    pub fn miner_blocks(&self, key: &str, before: Option<u32>, limit: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached(
            "SELECT b.height, b.hash, b.time, b.ntx, b.fees, b.size, b.weight FROM blocks b LEFT JOIN pool_attr p ON p.hash = b.hash
             WHERE (CASE WHEN p.name IS NOT NULL THEN p.name WHEN b.tag != '' THEN b.tag ELSE b.cb_addr END) = ?1 AND b.height < ?2 ORDER BY b.height DESC LIMIT ?3",
        )?;
        let rows = q
            .query_map(params![key, before.map_or(i64::MAX, i64::from), limit], |r| {
                Ok(json!({"height": r.get::<_, i64>(0)?, "hash": r.get::<_, String>(1)?, "time": r.get::<_, i64>(2)?, "nTx": r.get::<_, Option<i64>>(3)?.unwrap_or(0), "totalFees": r.get::<_, Option<i64>>(4)?.unwrap_or(0), "size": r.get::<_, Option<i64>>(5)?.unwrap_or(0), "weight": r.get::<_, Option<i64>>(6)?.unwrap_or(0)}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// The first block of every difficulty epoch in the history, newest first, with the change against the epoch before it (when that one is stored too).
    pub fn adjustments(&self, epoch: u32, limit: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT height, time, difficulty FROM blocks WHERE height % ?1 = 0 AND height > 0 ORDER BY height DESC LIMIT ?2")?;
        let rows: Vec<(i64, i64, f64)> = q.query_map(params![epoch, limit + 1], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows
            .iter()
            .take(limit as usize)
            .enumerate()
            .map(|(i, (height, time, d))| {
                let prev = rows.get(i + 1).filter(|p| p.0 == height - epoch as i64);
                json!({"height": height, "time": time, "difficulty": d,
                       "changePct": prev.filter(|p| p.2 > 0.0).map(|p| (d / p.2 - 1.0) * 100.0), "epochSecs": prev.map(|p| time - p.1)})
            })
            .collect())
    }

    /// The blocks a reorg replaced, newest first.
    pub fn stale(&self, limit: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT hash, height, time, ntx, fees, tag, cb_addr, seen FROM stale ORDER BY seen DESC, height DESC LIMIT ?")?;
        let rows = q
            .query_map([limit], |r| {
                let (hash, tag, addr): (String, Option<String>, Option<String>) = (r.get(0)?, r.get(5)?, r.get(6)?);
                let (height, time, ntx, fees, seen): (i64, i64, Option<i64>, Option<i64>, i64) = (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(7)?);
                Ok(json!({"hash": hash, "height": height, "time": time, "nTx": ntx, "totalFees": fees, "tag": tag.unwrap_or_default(), "address": addr.unwrap_or_default(), "replacedAt": seen}))
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Records a replaced transaction and forgets replacements older than `keep_from`.
    pub fn put_replaced(&self, r: &Replaced, keep_from: i64) -> Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO replaced(txid, by, time, fee, vsize, by_fee, by_vsize, signalled) VALUES(?, ?, ?, ?, ?, ?, ?, ?)",
            params![r.txid, r.by, r.time, r.fee, r.vsize as i64, r.by_fee, r.by_vsize as i64, r.signalled as i64],
        )?;
        db.execute("DELETE FROM replaced WHERE time < ?", [keep_from])?;
        Ok(())
    }

    fn replaced_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
        let (txid, by): (String, String) = (r.get(0)?, r.get(1)?);
        let (time, fee, vsize, by_fee, by_vsize, signalled): (i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, i64) = (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?);
        Ok(json!({"txid": txid, "by": by, "time": time, "fee": fee, "vsize": vsize, "byFee": by_fee, "byVsize": by_vsize, "signalled": signalled != 0}))
    }

    pub fn replaced_list(&self, limit: i64) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT txid, by, time, fee, vsize, by_fee, by_vsize, signalled FROM replaced ORDER BY time DESC LIMIT ?")?;
        let rows = q.query_map([limit], Self::replaced_json)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn replaced_of(&self, txid: &str) -> Result<Option<Value>> {
        let db = self.db.lock().unwrap();
        Ok(db.query_row("SELECT txid, by, time, fee, vsize, by_fee, by_vsize, signalled FROM replaced WHERE txid = ?", [txid], Self::replaced_json).optional()?)
    }

    pub fn replaces(&self, by: &str) -> Result<Vec<Value>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT txid, by, time, fee, vsize, by_fee, by_vsize, signalled FROM replaced WHERE by = ? ORDER BY time DESC LIMIT 50")?;
        let rows = q.query_map([by], Self::replaced_json)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Remembers which pool a block hash was attributed to (kept by hash, so a reorg cannot move it to another block).
    pub fn set_pool(&self, hash: &str, name: &str, now: i64) -> Result<()> {
        self.db.lock().unwrap().execute("INSERT OR REPLACE INTO pool_attr(hash, name, time) VALUES(?, ?, ?)", params![hash, name, now])?;
        Ok(())
    }

    pub fn pools(&self, limit: i64) -> Result<Vec<(String, String)>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare_cached("SELECT hash, name FROM pool_attr ORDER BY time DESC LIMIT ?")?;
        let rows = q.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }
}

fn delete_height(tx: &rusqlite::Transaction, height: u32) -> Result<()> {
    for t in ["blocks", "txs", "outs", "ins", "addr_tx"] {
        tx.execute(&format!("DELETE FROM {t} WHERE height = ?"), [height])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(height: u32, hash: &str) -> BlockRows {
        BlockRows { height, hash: hash.into(), time: 1000 + height as u64, ..Default::default() }
    }

    #[test]
    fn address_balance_history_and_utxos_follow_the_rows() {
        let s = Store::open(":memory:").unwrap();
        let mut b1 = block(10, "h10");
        b1.txs = vec![("t1".into(), 0), ("t2".into(), 1)];
        b1.outs = vec![("t1".into(), 0, "A".into(), 500), ("t2".into(), 0, "A".into(), 300), ("t2".into(), 1, "B".into(), 200)];
        b1.addr_tx = vec![("A".into(), 0, "t1".into(), 500), ("A".into(), 1, "t2".into(), 300), ("B".into(), 1, "t2".into(), 200)];
        s.put(&b1).unwrap();
        let mut b2 = block(11, "h11");
        b2.txs = vec![("t3".into(), 0)];
        b2.ins = vec![("t1".into(), 0, "t3".into(), "A".into(), 500)];
        b2.outs = vec![("t3".into(), 0, "C".into(), 450)];
        b2.addr_tx = vec![("A".into(), 0, "t3".into(), -500), ("C".into(), 0, "t3".into(), 450)];
        s.put(&b2).unwrap();
        let a = s.address("A").unwrap();
        assert_eq!((a["received"].as_i64(), a["spent"].as_i64(), a["balance"].as_i64(), a["nUtxo"].as_i64(), a["nTx"].as_i64()), (Some(800), Some(500), Some(300), Some(1), Some(3)));
        let (rows, more) = s.address_txs("A", None, 2).unwrap();
        assert!(more);
        assert_eq!(rows.iter().map(|r| r["txid"].as_str().unwrap()).collect::<Vec<_>>(), ["t3", "t2"]);
        let (rows, more) = s.address_txs("A", Some((10, 1)), 2).unwrap();
        assert!(!more);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["txid"], "t1");
        assert_eq!(rows[0]["time"], 1010);
        assert_eq!(s.address_utxos("A", 10).unwrap().len(), 1);
        assert_eq!(s.tx_height("t3").unwrap(), Some(11));
        assert_eq!(s.range().unwrap(), Some((10, 11)));
    }

    #[test]
    fn adjustments_compare_each_epoch_start_with_the_one_before() {
        let s = Store::open(":memory:").unwrap();
        for (h, t, d) in [(2016u32, 10_000u64, 2.0), (4032, 10_000 + 2016 * 30, 4.0), (8064, 99_999, 5.0), (5, 1, 1.0)] {
            let mut b = block(h, &format!("h{h}"));
            b.time = t;
            b.difficulty = d;
            s.put(&b).unwrap();
        }
        let a = s.adjustments(2016, 10).unwrap();
        assert_eq!(a.len(), 3);
        // 8064 has no stored neighbour 2016 blocks earlier, so no change is claimed
        assert_eq!((a[0]["height"].as_i64(), a[0]["changePct"].is_null()), (Some(8064), true));
        assert_eq!((a[1]["height"].as_i64(), a[1]["changePct"].as_f64(), a[1]["epochSecs"].as_i64()), (Some(4032), Some(100.0), Some(2016 * 30)));
        assert!(a[2]["changePct"].is_null());
    }

    #[test]
    fn a_registry_name_beats_the_tag_and_stays_with_its_block_hash() {
        let s = Store::open(":memory:").unwrap();
        for (h, tag) in [(1u32, "poolA"), (2, "poolA"), (3, "other")] {
            let mut b = block(h, &format!("h{h}"));
            b.tag = tag.into();
            s.put(&b).unwrap();
        }
        s.set_pool("h1", "Elektron PPLNS Pool", 5).unwrap();
        s.set_pool("h3", "Elektron PPLNS Pool", 6).unwrap();
        let (_, m) = s.miners(0).unwrap();
        assert_eq!((m[0]["key"].as_str(), m[0]["kind"].as_str(), m[0]["blocks"].as_i64()), (Some("Elektron PPLNS Pool"), Some("pool"), Some(2)));
        assert_eq!((m[1]["key"].as_str(), m[1]["kind"].as_str()), (Some("poolA"), Some("tag")));
        // a reorg replaces height 1: the new block has another hash and no name
        s.delete_from(1).unwrap();
        s.put(&block(1, "h1b")).unwrap();
        let (_, m) = s.miners(0).unwrap();
        assert!(m.iter().all(|r| r["key"] != "Elektron PPLNS Pool"));
        assert_eq!(s.pools(10).unwrap().len(), 2);
        let r = Replaced { txid: "old".into(), by: "new".into(), time: 100, fee: 1000, vsize: 200, by_fee: 3000, by_vsize: 210, signalled: false };
        s.put_replaced(&r, 0).unwrap();
        assert_eq!(s.replaced_list(5).unwrap().len(), 1);
        assert_eq!(s.replaced_of("old").unwrap().unwrap()["by"], "new");
        assert_eq!(s.replaces("new").unwrap()[0]["signalled"], false);
        assert!(s.replaced_of("nope").unwrap().is_none());
        s.put_replaced(&Replaced { txid: "older".into(), time: 50, ..r.clone() }, 60).unwrap();
        assert_eq!(s.replaced_list(5).unwrap().len(), 1);
        let st = s.stale(10).unwrap();
        assert_eq!(st.len(), 3);
        assert!(st.iter().any(|b| b["hash"] == "h1" && b["height"] == 1));
    }

    #[test]
    fn graphs_and_miners_group_the_history() {
        let s = Store::open(":memory:").unwrap();
        for (h, t, tag, addr, fees) in [(1u32, 1000i64, "poolA", "a1", 10i64), (2, 1060, "poolA", "a1", 20), (3, 1120, "", "b1", 30), (4, 5000, "poolA", "a2", 40)] {
            let mut b = block(h, &format!("h{h}"));
            b.time = t as u64;
            b.tag = tag.into();
            b.cb_addr = addr.into();
            b.fees = fees;
            b.n_tx = 2;
            b.difficulty = 4.0;
            b.pq_spends = if h == 3 { 6 } else { 0 };
            s.put(&b).unwrap();
        }
        let g = s.graph(1000, 600).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!((g[0]["n"].as_i64(), g[0]["fees"].as_f64(), g[0]["pqSpends"].as_i64(), g[0]["t"].as_i64()), (Some(3), Some(20.0), Some(6), Some(1000)));
        assert_eq!(g[1]["t"], 1000 + 6 * 600);
        let (total, miners) = s.miners(1000).unwrap();
        assert_eq!((total["blocks"].as_i64(), total["fees"].as_i64()), (Some(4), Some(100)));
        // the tag wins over the address: poolA has 3 blocks, the untagged block is listed by its address
        assert_eq!((miners[0]["key"].as_str(), miners[0]["blocks"].as_i64(), miners[0]["kind"].as_str()), (Some("poolA"), Some(3), Some("tag")));
        assert_eq!((miners[1]["key"].as_str(), miners[1]["kind"].as_str()), (Some("b1"), Some("address")));
        s.put_mempool(1000, 5, 700, 900, 0).unwrap();
        s.put_mempool(1030, 7, 900, 1100, 0).unwrap();
        let m = s.mempool_graph(1000, 600).unwrap();
        assert_eq!((m.len(), m[0]["count"].as_f64(), m[0]["peak"].as_i64()), (1, Some(6.0), Some(7)));
        s.put_mempool(5000, 1, 1, 1, 2000).unwrap();
        assert_eq!(s.mempool_graph(0, 600).unwrap().len(), 1);
    }

    #[test]
    fn a_reorg_removes_the_replaced_blocks_and_pruning_keeps_the_history() {
        let s = Store::open(":memory:").unwrap();
        for h in 5..9 {
            let mut b = block(h, &format!("h{h}"));
            b.txs = vec![(format!("t{h}"), 0)];
            s.put(&b).unwrap();
        }
        s.delete_from(8).unwrap();
        assert_eq!((s.hash_at(8).unwrap(), s.range().unwrap()), (None, Some((5, 7))));
        s.prune(7).unwrap();
        assert_eq!((s.tx_height("t6").unwrap(), s.tx_height("t7").unwrap()), (None, Some(7)));
        assert_eq!(s.range().unwrap(), Some((7, 7)));
        assert!(s.hash_at(5).unwrap().is_some());
        // writing a height again replaces it
        let mut b = block(7, "other");
        b.txs = vec![("tx7b".into(), 0)];
        s.put(&b).unwrap();
        assert_eq!((s.tx_height("t7").unwrap(), s.tx_height("tx7b").unwrap(), s.hash_at(7).unwrap().as_deref()), (None, Some(7), Some("other")));
    }
}
