use anyhow::{anyhow, Result};
use rusqlite::{params, Connection};
use std::sync::mpsc;
use tokio::sync::oneshot;

pub const LEPTON: i64 = 100_000_000;

#[allow(dead_code)]
pub const MODE_SOLO: i64 = 0;
pub const MODE_PPLNS: i64 = 1;
pub const MODE_PPS: i64 = 2;
/// Photon channels (non-custodial coinbase payouts): shares are only used to derive the payout plan.
pub const MODE_PHOTON: i64 = 3;

pub struct ShareRow {
    pub minute: i64,
    pub account: String,
    pub mode: i64,
    pub diff: f64,
    pub count: u64,
}

pub struct BlockRec {
    pub hash: String,
    pub height: u32,
    pub account: String,
    pub worker: String,
    pub mode: i64,
    pub reward: i64,
    pub subsidy: i64,
    pub net_diff: f64,
    pub found_at: i64,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct AccountInfo {
    pub confirmed: i64,
    pub pending: i64,
    pub paid: i64,
}

pub fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS share_buckets(minute INTEGER NOT NULL, account TEXT NOT NULL, mode INTEGER NOT NULL, diff REAL NOT NULL, cnt INTEGER NOT NULL, PRIMARY KEY(minute, account, mode)) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS idx_buckets_mode_minute ON share_buckets(mode, minute);
         CREATE TABLE IF NOT EXISTS blocks(hash TEXT PRIMARY KEY, height INTEGER NOT NULL, account TEXT NOT NULL, worker TEXT NOT NULL, mode INTEGER NOT NULL, reward INTEGER NOT NULL, subsidy INTEGER NOT NULL, net_diff REAL NOT NULL, found_at INTEGER NOT NULL, status TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS credits(block_hash TEXT NOT NULL, account TEXT NOT NULL, amount INTEGER NOT NULL, status TEXT NOT NULL, PRIMARY KEY(block_hash, account));
         CREATE TABLE IF NOT EXISTS balance(account TEXT PRIMARY KEY, confirmed INTEGER NOT NULL DEFAULT 0, paid INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS payouts(id INTEGER PRIMARY KEY AUTOINCREMENT, created_at INTEGER NOT NULL, txid TEXT, status TEXT NOT NULL, total INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS payout_items(payout_id INTEGER NOT NULL, account TEXT NOT NULL, amount INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS idx_blocks_account ON blocks(account, height);
         CREATE INDEX IF NOT EXISTS idx_payout_items_account ON payout_items(account, payout_id);
         CREATE TABLE IF NOT EXISTS pool_history(minute INTEGER PRIMARY KEY, hashrate REAL NOT NULL, miners INTEGER NOT NULL, ok INTEGER NOT NULL, stale INTEGER NOT NULL, dup INTEGER NOT NULL, net_diff REAL NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS device_history(minute INTEGER NOT NULL, device TEXT NOT NULL, name TEXT NOT NULL, hashrate REAL NOT NULL, workers INTEGER NOT NULL, PRIMARY KEY(minute, device)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS device_best(device TEXT PRIMARY KEY, name TEXT NOT NULL, best REAL NOT NULL, updated INTEGER NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS device_learned(key TEXT PRIMARY KEY, hashrate REAL NOT NULL, job_ms REAL NOT NULL, clean INTEGER NOT NULL, samples INTEGER NOT NULL, updated INTEGER NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS photon_trust(key TEXT PRIMARY KEY, passes INTEGER NOT NULL, fails INTEGER NOT NULL, last_fail INTEGER NOT NULL, banned_until INTEGER NOT NULL, updated INTEGER NOT NULL) WITHOUT ROWID;",
    )?;
    Ok(())
}

/// Adds aggregated shares; PPS rows are credited at `value_per_diff` leptons per unit of difficulty,
/// but never more than `cap_per_share` per share (no share may be worth more than a whole block).
pub fn add_shares(conn: &mut Connection, rows: &[ShareRow], pps: Option<(f64, i64)>) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut up = tx.prepare_cached(
            "INSERT INTO share_buckets(minute, account, mode, diff, cnt) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(minute, account, mode) DO UPDATE SET diff = diff + excluded.diff, cnt = cnt + excluded.cnt",
        )?;
        let mut credit: std::collections::HashMap<&str, f64> = std::collections::HashMap::new();
        for r in rows {
            up.execute(params![r.minute, r.account, r.mode, r.diff, r.count as i64])?;
            if r.mode == MODE_PPS {
                if let Some((value, cap)) = pps {
                    *credit.entry(r.account.as_str()).or_default() += (r.diff * value).min(cap as f64 * r.count as f64);
                }
            }
        }
        let mut bal = tx.prepare_cached(
            "INSERT INTO balance(account, confirmed) VALUES(?1, ?2) ON CONFLICT(account) DO UPDATE SET confirmed = confirmed + excluded.confirmed",
        )?;
        for (acc, v) in credit {
            let amount = v.floor() as i64;
            if amount > 0 {
                bal.execute(params![acc, amount])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Rows of the remembered gateway trust: (key, passes, fails, last_fail, banned_until, updated).
pub type TrustRow = (String, i64, i64, i64, i64, i64);

pub fn trust_load(conn: &Connection, since: i64) -> Result<Vec<TrustRow>> {
    let mut stmt = conn.prepare("SELECT key, passes, fails, last_fail, banned_until, updated FROM photon_trust WHERE updated >= ?1")?;
    let rows = stmt.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

pub fn trust_save(conn: &mut Connection, rows: &[TrustRow], delete: &[String]) -> Result<()> {
    let tx = conn.transaction()?;
    for r in rows {
        tx.execute("INSERT OR REPLACE INTO photon_trust(key, passes, fails, last_fail, banned_until, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![r.0, r.1, r.2, r.3, r.4, r.5])?;
    }
    for k in delete {
        tx.execute("DELETE FROM photon_trust WHERE key = ?1", params![k])?;
    }
    tx.commit()?;
    Ok(())
}

/// Splits `distributable` over the newest PPLNS shares up to `window_diff` of difficulty.
pub fn pplns_split(conn: &Connection, window_diff: f64, distributable: i64) -> Result<Vec<(String, i64)>> {
    window_split(conn, MODE_PPLNS, window_diff, distributable)
}

/// Same split for the shares of any mode.
pub fn window_split(conn: &Connection, mode: i64, window_diff: f64, distributable: i64) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare_cached("SELECT minute, account, diff FROM share_buckets WHERE mode = ?1 ORDER BY minute DESC")?;
    let mut rows = stmt.query(params![mode])?;
    let mut taken: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    let (mut acc_total, mut current_minute, mut group): (f64, Option<i64>, Vec<(String, f64)>) = (0.0, None, Vec::new());
    let flush = |group: &mut Vec<(String, f64)>, acc_total: &mut f64, taken: &mut std::collections::HashMap<String, f64>| -> bool {
        let t: f64 = group.iter().map(|(_, d)| *d).sum();
        if t <= 0.0 {
            group.clear();
            return false;
        }
        let room = window_diff - *acc_total;
        let frac = if t <= room { 1.0 } else { (room / t).max(0.0) };
        for (a, d) in group.drain(..) {
            *taken.entry(a).or_default() += d * frac;
        }
        *acc_total += t * frac;
        *acc_total >= window_diff
    };
    let mut done = false;
    while let Some(r) = rows.next()? {
        let (m, a, d): (i64, String, f64) = (r.get(0)?, r.get(1)?, r.get(2)?);
        if current_minute.is_some() && current_minute != Some(m) && flush(&mut group, &mut acc_total, &mut taken) {
            done = true;
            break;
        }
        current_minute = Some(m);
        group.push((a, d));
    }
    if !done {
        flush(&mut group, &mut acc_total, &mut taken);
    }
    let total: f64 = taken.values().sum();
    if total <= 0.0 {
        return Ok(Vec::new());
    }
    let mut out: Vec<(String, i64)> = taken.into_iter().map(|(a, d)| (a, (distributable as f64 * d / total).floor() as i64)).filter(|(_, v)| *v > 0).collect();
    out.sort();
    Ok(out)
}

/// Records a found block. For a PPLNS finder the reward minus fee is split over the current window as pending credits.
pub fn record_block(conn: &mut Connection, b: &BlockRec, window_factor: f64, fee_pct: f64) -> Result<Vec<(String, i64)>> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO blocks(hash, height, account, worker, mode, reward, subsidy, net_diff, found_at, status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'found')",
        params![b.hash, b.height, b.account, b.worker, b.mode, b.reward, b.subsidy, b.net_diff, b.found_at],
    )?;
    let mut credits = Vec::new();
    if b.mode == MODE_PPLNS {
        let distributable = (b.reward as f64 * (1.0 - fee_pct / 100.0)).floor() as i64;
        credits = pplns_split(&tx, window_factor * b.net_diff, distributable)?;
        for (acc, amount) in &credits {
            tx.execute("INSERT OR IGNORE INTO credits(block_hash, account, amount, status) VALUES(?1,?2,?3,'pending')", params![b.hash, acc, amount])?;
        }
    }
    tx.commit()?;
    Ok(credits)
}

/// Moves a block through found, maturing, mature or orphaned and settles its PPLNS credits.
pub fn set_block_status(conn: &mut Connection, hash: &str, status: &str) -> Result<()> {
    let tx = conn.transaction()?;
    let old: Option<String> = tx.query_row("SELECT status FROM blocks WHERE hash = ?1", params![hash], |r| r.get(0)).ok();
    let Some(old) = old else { return Ok(()) };
    if old == status || old == "mature" || old == "orphaned" {
        return Ok(());
    }
    tx.execute("UPDATE blocks SET status = ?2 WHERE hash = ?1", params![hash, status])?;
    if status == "mature" {
        let rows: Vec<(String, i64)> = {
            let mut st = tx.prepare("SELECT account, amount FROM credits WHERE block_hash = ?1 AND status = 'pending'")?;
            let v = st.query_map(params![hash], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
            v
        };
        for (acc, amount) in rows {
            tx.execute("INSERT INTO balance(account, confirmed) VALUES(?1, ?2) ON CONFLICT(account) DO UPDATE SET confirmed = confirmed + excluded.confirmed", params![acc, amount])?;
        }
        tx.execute("UPDATE credits SET status = 'confirmed' WHERE block_hash = ?1 AND status = 'pending'", params![hash])?;
    } else if status == "orphaned" {
        tx.execute("UPDATE credits SET status = 'cancelled' WHERE block_hash = ?1 AND status = 'pending'", params![hash])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn open_blocks(conn: &Connection) -> Result<Vec<String>> {
    let mut st = conn.prepare("SELECT hash FROM blocks WHERE status IN ('found','maturing')")?;
    let v = st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn payable(conn: &Connection, min_amount: i64) -> Result<Vec<(String, i64)>> {
    let mut st = conn.prepare("SELECT account, confirmed FROM balance WHERE confirmed >= ?1 AND confirmed > 0 ORDER BY account")?;
    let v = st.query_map(params![min_amount], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn liabilities(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT COALESCE(SUM(confirmed), 0) FROM balance", [], |r| r.get(0))?)
}

/// Reserves the amounts for a payout (debits the confirmed balance) and returns the payout id.
pub fn begin_payout(conn: &mut Connection, items: &[(String, i64)], now: i64) -> Result<i64> {
    let tx = conn.transaction()?;
    let total: i64 = items.iter().map(|(_, a)| *a).sum();
    tx.execute("INSERT INTO payouts(created_at, status, total) VALUES(?1, 'pending', ?2)", params![now, total])?;
    let id = tx.last_insert_rowid();
    for (acc, amount) in items {
        let n = tx.execute("UPDATE balance SET confirmed = confirmed - ?2 WHERE account = ?1 AND confirmed >= ?2", params![acc, amount])?;
        if n != 1 {
            return Err(anyhow!("balance of {acc} is below the payout amount"));
        }
        tx.execute("INSERT INTO payout_items(payout_id, account, amount) VALUES(?1,?2,?3)", params![id, acc, amount])?;
    }
    tx.commit()?;
    Ok(id)
}

pub fn finish_payout(conn: &mut Connection, id: i64, txid: &str) -> Result<()> {
    let tx = conn.transaction()?;
    let n = tx.execute("UPDATE payouts SET status = 'broadcast', txid = ?2 WHERE id = ?1 AND status = 'pending'", params![id, txid])?;
    if n == 1 {
        tx.execute(
            "UPDATE balance SET paid = paid + (SELECT amount FROM payout_items WHERE payout_id = ?1 AND account = balance.account) WHERE account IN (SELECT account FROM payout_items WHERE payout_id = ?1)",
            params![id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn fail_payout(conn: &mut Connection, id: i64) -> Result<()> {
    let tx = conn.transaction()?;
    let n = tx.execute("UPDATE payouts SET status = 'failed' WHERE id = ?1 AND status = 'pending'", params![id])?;
    if n == 1 {
        tx.execute(
            "UPDATE balance SET confirmed = confirmed + (SELECT amount FROM payout_items WHERE payout_id = ?1 AND account = balance.account) WHERE account IN (SELECT account FROM payout_items WHERE payout_id = ?1)",
            params![id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Takes a payout back that the node refused for its weight: the balances are restored and the rows are removed, so that
/// splitting a payout into smaller ones leaves no failed attempts in the history.
pub fn discard_payout(conn: &mut Connection, id: i64) -> Result<()> {
    let tx = conn.transaction()?;
    let n = tx.execute("UPDATE payouts SET status = 'discarded' WHERE id = ?1 AND status = 'pending'", params![id])?;
    if n == 1 {
        tx.execute(
            "UPDATE balance SET confirmed = confirmed + (SELECT amount FROM payout_items WHERE payout_id = ?1 AND account = balance.account) WHERE account IN (SELECT account FROM payout_items WHERE payout_id = ?1)",
            params![id],
        )?;
        tx.execute("DELETE FROM payout_items WHERE payout_id = ?1", params![id])?;
        tx.execute("DELETE FROM payouts WHERE id = ?1", params![id])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn pending_payouts(conn: &Connection) -> Result<Vec<i64>> {
    let mut st = conn.prepare("SELECT id FROM payouts WHERE status = 'pending'")?;
    let v = st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn account_info(conn: &Connection, account: &str) -> Result<AccountInfo> {
    let (confirmed, paid) = conn
        .query_row("SELECT confirmed, paid FROM balance WHERE account = ?1", params![account], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .unwrap_or((0, 0));
    let pending: i64 = conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM credits WHERE account = ?1 AND status = 'pending'", params![account], |r| r.get(0))?;
    Ok(AccountInfo { confirmed, pending, paid })
}

pub struct BlockRow {
    pub hash: String,
    pub height: i64,
    pub account: String,
    pub worker: String,
    pub mode: i64,
    pub status: String,
    pub found_at: i64,
}

pub fn recent_blocks(conn: &Connection, limit: i64) -> Result<Vec<BlockRow>> {
    let mut st = conn.prepare("SELECT hash, height, account, worker, mode, status, found_at FROM blocks ORDER BY found_at DESC, height DESC LIMIT ?1")?;
    let v = st
        .query_map(params![limit], |r| Ok(BlockRow { hash: r.get(0)?, height: r.get(1)?, account: r.get(2)?, worker: r.get(3)?, mode: r.get(4)?, status: r.get(5)?, found_at: r.get(6)? }))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

/// One page of the pool's blocks, newest first, and the total number of blocks.
pub fn blocks_page(conn: &Connection, offset: i64, limit: i64) -> Result<Vec<BlockRow>> {
    let mut st = conn.prepare("SELECT hash, height, account, worker, mode, status, found_at FROM blocks ORDER BY found_at DESC, height DESC LIMIT ?1 OFFSET ?2")?;
    let v = st
        .query_map(params![limit, offset], |r| Ok(BlockRow { hash: r.get(0)?, height: r.get(1)?, account: r.get(2)?, worker: r.get(3)?, mode: r.get(4)?, status: r.get(5)?, found_at: r.get(6)? }))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn block_count(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM blocks", [], |r| r.get(0))?)
}

/// One page of the broadcast payouts of the pool (those with a transaction), newest first, and their number.
pub fn payouts_page(conn: &Connection, offset: i64, limit: i64) -> Result<Vec<PayoutRow>> {
    let mut st = conn.prepare("SELECT id, created_at, txid, status, total FROM payouts WHERE txid IS NOT NULL ORDER BY id DESC LIMIT ?1 OFFSET ?2")?;
    let v = st.query_map(params![limit, offset], |r| Ok(PayoutRow { id: r.get(0)?, created_at: r.get(1)?, txid: r.get(2)?, status: r.get(3)?, amount: r.get(4)? }))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn payout_count(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM payouts WHERE txid IS NOT NULL", [], |r| r.get(0))?)
}

pub struct PayoutRow {
    pub id: i64,
    pub created_at: i64,
    pub txid: Option<String>,
    pub status: String,
    pub amount: i64,
}

pub fn recent_payouts(conn: &Connection, limit: i64) -> Result<Vec<PayoutRow>> {
    let mut st = conn.prepare("SELECT id, created_at, txid, status, total FROM payouts ORDER BY id DESC LIMIT ?1")?;
    let v = st.query_map(params![limit], |r| Ok(PayoutRow { id: r.get(0)?, created_at: r.get(1)?, txid: r.get(2)?, status: r.get(3)?, amount: r.get(4)? }))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn account_payouts(conn: &Connection, account: &str, limit: i64) -> Result<Vec<PayoutRow>> {
    account_payouts_page(conn, account, 0, limit)
}

/// One page of the payouts of an account, newest first.
pub fn account_payouts_page(conn: &Connection, account: &str, offset: i64, limit: i64) -> Result<Vec<PayoutRow>> {
    let mut st = conn.prepare(
        "SELECT p.id, p.created_at, p.txid, p.status, i.amount FROM payouts p JOIN payout_items i ON i.payout_id = p.id WHERE i.account = ?1 AND p.status != 'failed' ORDER BY p.id DESC LIMIT ?2 OFFSET ?3",
    )?;
    let v = st.query_map(params![account, limit, offset], |r| Ok(PayoutRow { id: r.get(0)?, created_at: r.get(1)?, txid: r.get(2)?, status: r.get(3)?, amount: r.get(4)? }))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

/// (mode, summed difficulty, share count) of an account since the given minute.
pub fn account_shares(conn: &Connection, account: &str, since_minute: i64) -> Result<Vec<(i64, f64, i64)>> {
    let mut st = conn.prepare("SELECT mode, SUM(diff), SUM(cnt) FROM share_buckets WHERE account = ?1 AND minute >= ?2 GROUP BY mode")?;
    let v = st.query_map(params![account, since_minute], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn blocks_by_status(conn: &Connection) -> Result<Vec<(String, i64)>> {
    let mut st = conn.prepare("SELECT status, COUNT(*) FROM blocks GROUP BY status")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub struct CreditRow {
    pub height: i64,
    pub hash: String,
    pub amount: i64,
    pub status: String,
    pub block_status: String,
}

/// PPLNS credits of an account per block, newest first.
pub fn account_credits(conn: &Connection, account: &str, limit: i64) -> Result<Vec<CreditRow>> {
    account_credits_page(conn, account, 0, limit)
}

/// One page of the open credits of an account (not yet paid), newest block first, and their number.
pub fn account_credits_page(conn: &Connection, account: &str, offset: i64, limit: i64) -> Result<Vec<CreditRow>> {
    let mut st = conn.prepare(
        "SELECT b.height, c.block_hash, c.amount, c.status, b.status FROM credits c JOIN blocks b ON b.hash = c.block_hash WHERE c.account = ?1 ORDER BY b.height DESC LIMIT ?2 OFFSET ?3",
    )?;
    let v = st
        .query_map(params![account, limit, offset], |r| Ok(CreditRow { height: r.get(0)?, hash: r.get(1)?, amount: r.get(2)?, status: r.get(3)?, block_status: r.get(4)? }))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn account_blocks(conn: &Connection, account: &str, limit: i64) -> Result<Vec<BlockRow>> {
    account_blocks_page(conn, account, 0, limit)
}

/// One page of the blocks found by an account, newest first.
pub fn account_blocks_page(conn: &Connection, account: &str, offset: i64, limit: i64) -> Result<Vec<BlockRow>> {
    let mut st = conn.prepare("SELECT hash, height, account, worker, mode, status, found_at FROM blocks WHERE account = ?1 ORDER BY height DESC LIMIT ?2 OFFSET ?3")?;
    let v = st
        .query_map(params![account, limit, offset], |r| Ok(BlockRow { hash: r.get(0)?, height: r.get(1)?, account: r.get(2)?, worker: r.get(3)?, mode: r.get(4)?, status: r.get(5)?, found_at: r.get(6)? }))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn account_credit_count(conn: &Connection, account: &str) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM credits WHERE account = ?1", params![account], |r| r.get(0))?)
}

/// Totals over all blocks of an account: (count, per mode, per status).
pub fn account_block_stats(conn: &Connection, account: &str) -> Result<(i64, Vec<(i64, i64)>, Vec<(String, i64)>)> {
    let by_mode = conn.prepare("SELECT mode, COUNT(*) FROM blocks WHERE account = ?1 GROUP BY mode")?.query_map(params![account], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
    let by_status = conn.prepare("SELECT status, COUNT(*) FROM blocks WHERE account = ?1 GROUP BY status")?.query_map(params![account], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok((by_mode.iter().map(|(_, n)| n).sum(), by_mode, by_status))
}

/// (number, summed amount) of the payouts of an account.
pub fn account_payout_stats(conn: &Connection, account: &str) -> Result<(i64, i64)> {
    Ok(conn.query_row("SELECT COUNT(*), COALESCE(SUM(i.amount), 0) FROM payouts p JOIN payout_items i ON i.payout_id = p.id WHERE i.account = ?1 AND p.status != 'failed'", params![account], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// (start minute of the slot, summed difficulty) in slots of `slot_minutes`, oldest first.
pub fn account_history(conn: &Connection, account: &str, since_minute: i64, slot_minutes: i64) -> Result<Vec<(i64, f64)>> {
    let mut st = conn.prepare("SELECT (minute / ?3) * ?3, SUM(diff) FROM share_buckets WHERE account = ?1 AND minute >= ?2 GROUP BY 1 ORDER BY 1")?;
    let v = st.query_map(params![account, since_minute, slot_minutes], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn blocks_since(conn: &Connection, ts: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM blocks WHERE found_at >= ?1 AND status != 'orphaned'", params![ts], |r| r.get(0))?)
}

/// One pool-wide sample per minute (the average hash rate of that minute, miners online, share counts of that minute, network difficulty).
pub struct HistoryRow {
    pub minute: i64,
    pub hashrate: f64,
    pub miners: i64,
    pub ok: i64,
    pub stale: i64,
    pub dup: i64,
    pub net_diff: f64,
}

pub fn add_history(conn: &Connection, r: &HistoryRow) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pool_history(minute, hashrate, miners, ok, stale, dup, net_diff) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![r.minute, r.hashrate, r.miners, r.ok, r.stale, r.dup, r.net_diff],
    )?;
    Ok(())
}

/// History in slots of `slot_minutes` since `since_minute`, oldest first: (slot start minute, mean hash rate, peak miners, summed ok, stale, dup shares, network difficulty).
pub fn history(conn: &Connection, since_minute: i64, slot_minutes: i64) -> Result<Vec<(i64, f64, i64, i64, i64, i64, f64)>> {
    let mut st = conn.prepare("SELECT (minute / ?2) * ?2, AVG(hashrate), MAX(miners), SUM(ok), SUM(stale), SUM(dup), MAX(net_diff) FROM pool_history WHERE minute >= ?1 GROUP BY 1 ORDER BY 1")?;
    let v = st.query_map(params![since_minute, slot_minutes.max(1)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn prune_history(conn: &Connection, older_than_minute: i64) -> Result<usize> {
    conn.execute("DELETE FROM device_history WHERE minute < ?1", params![older_than_minute])?;
    Ok(conn.execute("DELETE FROM pool_history WHERE minute < ?1", params![older_than_minute])?)
}

/// (slot minute, device key, display name, mean hash rate, working connections) per device type.
pub type DeviceRow = (i64, String, String, f64, i64);

pub fn add_device_history(conn: &mut Connection, rows: &[DeviceRow]) -> Result<()> {
    let tx = conn.transaction()?;
    for (minute, device, name, hashrate, workers) in rows {
        tx.execute("INSERT OR REPLACE INTO device_history(minute, device, name, hashrate, workers) VALUES (?1, ?2, ?3, ?4, ?5)", params![minute, device, name, hashrate, workers])?;
    }
    tx.commit()?;
    Ok(())
}

/// Per device type and slot of `slot_minutes` since `since_minute`: (slot start minute, key, name, mean hash rate, peak working connections), oldest first.
pub fn device_history(conn: &Connection, since_minute: i64, slot_minutes: i64) -> Result<Vec<DeviceRow>> {
    let mut st = conn.prepare("SELECT (minute / ?2) * ?2, device, MAX(name), AVG(hashrate), MAX(workers) FROM device_history WHERE minute >= ?1 GROUP BY 1, 2 ORDER BY 1, 2")?;
    let v = st.query_map(params![since_minute, slot_minutes.max(1)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

/// Raises the best share difficulty of a device type (never lowers it).
pub fn bump_device_best(conn: &Connection, device: &str, name: &str, best: f64, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO device_best(device, name, best, updated) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(device) DO UPDATE SET best = MAX(best, excluded.best), name = excluded.name, updated = excluded.updated",
        params![device, name, best, now],
    )?;
    Ok(())
}

/// What the pool has learned about a device type: (key, hash rate, job interval in ms (0 = none), wants clean jobs, samples).
pub type LearnedRow = (String, f64, f64, bool, u32);

pub fn save_learned(conn: &Connection, key: &str, hashrate: f64, job_ms: f64, clean: bool, samples: u32, now: i64) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO device_learned(key, hashrate, job_ms, clean, samples, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![key, hashrate, job_ms, clean as i64, samples as i64, now],
    )?;
    Ok(())
}

pub fn load_learned(conn: &Connection) -> Result<Vec<LearnedRow>> {
    let mut st = conn.prepare("SELECT key, hashrate, job_ms, clean, samples FROM device_learned")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get::<_, i64>(4)? as u32)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn prune_learned(conn: &Connection, older_than: i64) -> Result<usize> {
    Ok(conn.execute("DELETE FROM device_learned WHERE updated < ?1", params![older_than])?)
}

pub fn device_bests(conn: &Connection) -> Result<Vec<(String, f64)>> {
    let mut st = conn.prepare("SELECT device, best FROM device_best")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    Ok(v)
}

pub fn prune_shares(conn: &Connection, older_than_minute: i64) -> Result<usize> {
    Ok(conn.execute("DELETE FROM share_buckets WHERE minute < ?1", params![older_than_minute])?)
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// SQLite lives on its own thread; async code submits closures and awaits the result.
pub struct Ledger {
    tx: mpsc::Sender<Job>,
}

impl Ledger {
    pub fn open(path: &str) -> Result<Ledger> {
        let mut conn = Connection::open(path)?;
        init(&conn)?;
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new().name("ledger".into()).spawn(move || {
            while let Ok(job) = rx.recv() {
                job(&mut conn);
            }
        })?;
        Ok(Ledger { tx })
    }

    pub async fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static) -> Result<T> {
        let (rtx, rrx) = oneshot::channel();
        self.tx.send(Box::new(move |c| {
            let _ = rtx.send(f(c));
        })).map_err(|_| anyhow!("ledger thread stopped"))?;
        rrx.await.map_err(|_| anyhow!("ledger thread dropped the request"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }

    fn shares(c: &mut Connection, rows: &[(i64, &str, i64, f64)]) {
        let v: Vec<ShareRow> = rows.iter().map(|(m, a, mode, d)| ShareRow { minute: *m, account: a.to_string(), mode: *mode, diff: *d, count: 1 }).collect();
        add_shares(c, &v, None).unwrap();
    }

    fn block(hash: &str, mode: i64, reward: i64) -> BlockRec {
        BlockRec { hash: hash.into(), height: 100, account: "finder".into(), worker: "w".into(), mode, reward, subsidy: reward, net_diff: 1000.0, found_at: 0 }
    }

    #[test]
    fn pplns_splits_proportionally_after_fee() {
        let mut c = db();
        shares(&mut c, &[(10, "a", MODE_PPLNS, 100.0), (10, "b", MODE_PPLNS, 300.0), (10, "x", MODE_PPS, 999.0), (10, "s", MODE_SOLO, 999.0)]);
        let credits = record_block(&mut c, &block("h1", MODE_PPLNS, 10_000), 10.0, 1.0).unwrap();
        assert_eq!(credits, vec![("a".to_string(), 2475), ("b".to_string(), 7425)]);
        assert!(credits.iter().map(|(_, v)| v).sum::<i64>() <= 9_900);
    }

    #[test]
    fn pplns_window_cuts_the_oldest_shares_proportionally() {
        let mut c = db();
        shares(&mut c, &[(1, "old", MODE_PPLNS, 400.0), (2, "mid", MODE_PPLNS, 100.0), (3, "new", MODE_PPLNS, 100.0)]);
        // window 150: all of "new" (100) and half of "mid" (50), nothing of "old"
        let credits = record_block(&mut c, &block("h1", MODE_PPLNS, 3_000), 0.15, 0.0).unwrap();
        assert_eq!(credits, vec![("mid".to_string(), 1000), ("new".to_string(), 2000)]);
    }

    #[test]
    fn pplns_without_shares_credits_nobody() {
        let mut c = db();
        assert!(record_block(&mut c, &block("h1", MODE_PPLNS, 1000), 2.0, 1.0).unwrap().is_empty());
    }

    #[test]
    fn solo_and_pps_blocks_create_no_credits() {
        let mut c = db();
        shares(&mut c, &[(1, "a", MODE_PPLNS, 100.0)]);
        assert!(record_block(&mut c, &block("s", MODE_SOLO, 1000), 2.0, 1.0).unwrap().is_empty());
        assert!(record_block(&mut c, &block("p", MODE_PPS, 1000), 2.0, 1.0).unwrap().is_empty());
    }

    #[test]
    fn pps_shares_accrue_to_the_confirmed_balance() {
        let mut c = db();
        let rows = vec![
            ShareRow { minute: 1, account: "a".into(), mode: MODE_PPS, diff: 10.0, count: 2 },
            ShareRow { minute: 1, account: "a".into(), mode: MODE_PPLNS, diff: 50.0, count: 1 },
            ShareRow { minute: 2, account: "a".into(), mode: MODE_PPS, diff: 5.0, count: 1 },
        ];
        add_shares(&mut c, &rows, Some((100.0, 1_000_000))).unwrap();
        assert_eq!(account_info(&c, "a").unwrap(), AccountInfo { confirmed: 1500, pending: 0, paid: 0 });
    }

    #[test]
    fn a_pps_share_is_never_worth_more_than_the_cap() {
        let mut c = db();
        let rows = vec![ShareRow { minute: 1, account: "a".into(), mode: MODE_PPS, diff: 1000.0, count: 4 }];
        add_shares(&mut c, &rows, Some((1.0e12, 500))).unwrap();
        assert_eq!(account_info(&c, "a").unwrap().confirmed, 2000);
    }

    #[test]
    fn maturity_confirms_credits_and_orphans_cancel_them() {
        let mut c = db();
        shares(&mut c, &[(1, "a", MODE_PPLNS, 1.0)]);
        record_block(&mut c, &block("good", MODE_PPLNS, 1000), 10.0, 0.0).unwrap();
        record_block(&mut c, &block("bad", MODE_PPLNS, 500), 10.0, 0.0).unwrap();
        assert_eq!(account_info(&c, "a").unwrap(), AccountInfo { confirmed: 0, pending: 1500, paid: 0 });
        set_block_status(&mut c, "good", "maturing").unwrap();
        set_block_status(&mut c, "good", "mature").unwrap();
        set_block_status(&mut c, "bad", "orphaned").unwrap();
        set_block_status(&mut c, "good", "mature").unwrap();
        assert_eq!(account_info(&c, "a").unwrap(), AccountInfo { confirmed: 1000, pending: 0, paid: 0 });
        assert!(open_blocks(&c).unwrap().is_empty());
    }

    #[test]
    fn payout_reserve_finish_and_failure() {
        let mut c = db();
        shares(&mut c, &[(1, "a", MODE_PPLNS, 3.0), (1, "b", MODE_PPLNS, 1.0)]);
        record_block(&mut c, &block("h", MODE_PPLNS, 4000), 10.0, 0.0).unwrap();
        set_block_status(&mut c, "h", "mature").unwrap();
        assert_eq!(payable(&c, 3001).unwrap(), Vec::<(String, i64)>::new());
        let items = payable(&c, 1000).unwrap();
        assert_eq!(items, vec![("a".to_string(), 3000), ("b".to_string(), 1000)]);
        let id = begin_payout(&mut c, &items, 0).unwrap();
        assert_eq!(liabilities(&c).unwrap(), 0);
        assert_eq!(pending_payouts(&c).unwrap(), vec![id]);
        fail_payout(&mut c, id).unwrap();
        assert_eq!(liabilities(&c).unwrap(), 4000);
        let id2 = begin_payout(&mut c, &items, 0).unwrap();
        finish_payout(&mut c, id2, "txid").unwrap();
        finish_payout(&mut c, id2, "txid").unwrap();
        assert_eq!(account_info(&c, "a").unwrap(), AccountInfo { confirmed: 0, pending: 0, paid: 3000 });
        assert!(pending_payouts(&c).unwrap().is_empty());
        assert!(begin_payout(&mut c, &items, 0).is_err(), "no double payout of the same balance");
    }

    #[test]
    fn a_payout_the_node_refused_for_its_weight_leaves_no_trace() {
        let mut c = db();
        shares(&mut c, &[(1, "a", MODE_PPLNS, 3.0), (1, "b", MODE_PPLNS, 1.0)]);
        record_block(&mut c, &block("h", MODE_PPLNS, 4000), 10.0, 0.0).unwrap();
        set_block_status(&mut c, "h", "mature").unwrap();
        let items = payable(&c, 1000).unwrap();
        let id = begin_payout(&mut c, &items, 0).unwrap();
        assert_eq!(liabilities(&c).unwrap(), 0);
        discard_payout(&mut c, id).unwrap();
        assert_eq!(liabilities(&c).unwrap(), 4000, "the balances are back");
        assert!(pending_payouts(&c).unwrap().is_empty());
        assert!(recent_payouts(&c, 10).unwrap().is_empty(), "no failed attempt in the history");
        // the halves are paid on their own
        let (first, second) = (vec![items[0].clone()], vec![items[1].clone()]);
        for half in [first, second] {
            let id = begin_payout(&mut c, &half, 0).unwrap();
            finish_payout(&mut c, id, "tx").unwrap();
        }
        assert_eq!(liabilities(&c).unwrap(), 0);
        assert_eq!(recent_payouts(&c, 10).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn async_handle_runs_closures_on_the_ledger_thread() {
        let l = Ledger::open(":memory:").unwrap();
        l.call(|c| add_shares(c, &[ShareRow { minute: 1, account: "a".into(), mode: MODE_PPS, diff: 2.0, count: 1 }], Some((10.0, i64::MAX)))).await.unwrap();
        let info = l.call(|c| account_info(c, "a")).await.unwrap();
        assert_eq!(info.confirmed, 20);
    }

    #[test]
    fn device_history_is_grouped_by_slot_and_pruned() {
        let mut c = db();
        add_device_history(&mut c, &[(100, "bitaxe".into(), "Bitaxe".into(), 2.0e12, 3), (105, "bitaxe".into(), "Bitaxe".into(), 4.0e12, 5), (100, "other:x".into(), "x".into(), 1.0e6, 1)]).unwrap();
        let v = device_history(&c, 0, 10).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], (100, "bitaxe".to_string(), "Bitaxe".to_string(), 3.0e12, 5));
        assert_eq!(v[1].1, "other:x");
        prune_history(&c, 103).unwrap();
        assert_eq!(device_history(&c, 0, 1).unwrap().len(), 1);
    }
}
