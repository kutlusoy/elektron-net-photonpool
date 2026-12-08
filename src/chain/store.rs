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

pub struct Store {
    db: Mutex<Connection>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS blocks(height INTEGER PRIMARY KEY, hash TEXT NOT NULL, time INTEGER NOT NULL, size INTEGER, weight INTEGER, ntx INTEGER, fees INTEGER, subsidy INTEGER,
  median REAL, low REAL, high REAL, tag TEXT, difficulty REAL, pq_out INTEGER, pq_spends INTEGER, indexed INTEGER NOT NULL);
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
        Ok(Store { db: Mutex::new(db) })
    }

    /// Replaces the rows of one height, so an interrupted or repeated run never doubles anything.
    pub fn put(&self, b: &BlockRows) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        delete_height(&tx, b.height)?;
        tx.execute(
            "INSERT OR REPLACE INTO blocks VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,1)",
            params![b.height, b.hash, b.time as i64, b.size as i64, b.weight as i64, b.n_tx as i64, b.fees, b.subsidy, b.median, b.low, b.high, b.tag, b.difficulty, b.pq_out as i64, b.pq_spends as i64],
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

    pub fn size_bytes(&self) -> Result<i64> {
        Ok(self.db.lock().unwrap().query_row("SELECT page_count * page_size FROM pragma_page_count, pragma_page_size", [], |r| r.get(0))?)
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
