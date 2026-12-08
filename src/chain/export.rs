//! CSV exports of the graphs, the miner ranking, blocks and the history of an address.

use super::detail::{DetailError, ADDR_PAGE, BLOCKS_PAGE};
use super::Chain;
use serde_json::Value;

type Res<T> = Result<T, DetailError>;

/// Rows an address export holds at most.
const ADDRESS_ROWS: usize = 5000;
/// Blocks a block export holds at most.
const BLOCK_ROWS: u32 = 1000;

/// One field; a text that a spreadsheet would read as a formula gets a leading apostrophe.
fn field(v: &str) -> String {
    let v = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) && v.parse::<f64>().is_err() { format!("'{v}") } else { v.to_string() };
    if v.contains([',', '"', '\n', '\r']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v }
}

fn csv(head: &[&str], rows: Vec<Vec<String>>) -> String {
    let mut out = head.join(",");
    out.push('\n');
    for r in rows {
        out.push_str(&r.iter().map(|f| field(f)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

/// `2026-12-08T10:00:00Z` for unix seconds.
pub fn iso(t: i64) -> String {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

fn num(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |f| if f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { if f.abs() >= 1.0 { format!("{f:.4}") } else { format!("{f:e}") } }),
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

impl Chain {
    pub async fn export_graphs(&self, range: &str) -> Res<String> {
        let g = self.graphs(range).await?;
        let rows = g["points"].as_array().into_iter().flatten().map(|p| {
            let hash = match (p["n"].as_f64(), p["first"].as_f64(), p["last"].as_f64(), p["difficulty"].as_f64()) {
                (Some(n), Some(a), Some(b), Some(d)) if n > 1.0 && b > a => format!("{:.0}", d * 4294967296.0 / ((b - a) / (n - 1.0))),
                _ => String::new(),
            };
            let interval = match (p["n"].as_f64(), p["first"].as_f64(), p["last"].as_f64()) {
                (Some(n), Some(a), Some(b)) if n > 1.0 && b > a => format!("{:.1}", (b - a) / (n - 1.0)),
                _ => String::new(),
            };
            vec![iso(p["t"].as_i64().unwrap_or(0)), num(&p["difficulty"]), hash, interval, num(&p["n"]), num(&p["txs"]), num(&p["size"]), num(&p["weight"]), num(&p["fees"]), num(&p["pqOutputs"]), num(&p["pqSpends"])]
        }).collect();
        Ok(csv(&["time_utc", "difficulty", "hash_rate_hs", "block_interval_s", "blocks", "txs_per_block", "size_per_block", "weight_per_block", "fees_per_block_lepton", "pq_outputs", "pq_spends"], rows))
    }

    pub async fn export_mining(&self, range: &str) -> Res<String> {
        let m = self.mining(range).await?;
        let rows = m["miners"].as_array().into_iter().flatten().map(|p| vec![num(&p["key"]), num(&p["kind"]), num(&p["blocks"]), num(&p["fees"]), num(&p["subsidy"]), num(&p["lastHeight"])]).collect();
        Ok(csv(&["miner", "kind", "blocks", "fees_lepton", "subsidy_lepton", "last_height"], rows))
    }

    /// Blocks from `from` upwards, at most 1000, oldest first.
    pub async fn export_blocks(&self, from: u32, count: u32) -> Res<String> {
        let tip = self.snapshot().c.tip.height;
        let end = from.saturating_add(count.clamp(1, BLOCK_ROWS) - 1).min(tip);
        let mut rows = Vec::new();
        let mut top = end;
        loop {
            let list = self.blocks_from(top).await;
            for b in list.iter().rev().filter(|b| b.height >= from) {
                rows.push(vec![b.height.to_string(), b.hash.clone(), iso(b.time as i64), b.txs.to_string(), b.size.to_string(), b.weight.to_string(), b.fees.to_string(), b.subsidy.to_string(), format!("{:.2}", b.median), self.pools.name_of(&b.hash).unwrap_or_default()]);
            }
            if top < from + BLOCKS_PAGE {
                break;
            }
            top -= BLOCKS_PAGE;
        }
        rows.sort_by_key(|r| r[0].parse::<u32>().unwrap_or(0));
        rows.dedup_by(|a, b| a[0] == b[0]);
        Ok(csv(&["height", "hash", "time_utc", "txs", "size", "weight", "fees_lepton", "subsidy_lepton", "median_fee_rate", "pool"], rows))
    }

    /// The indexed history of an address, newest first.
    pub async fn export_address(&self, addr: &str) -> Res<String> {
        let mut rows = Vec::new();
        let mut after = None;
        while rows.len() < ADDRESS_ROWS {
            let page = self.address_txs(addr, after).await?;
            let list = page["txs"].as_array().cloned().unwrap_or_default();
            for r in &list {
                rows.push(vec![num(&r["txid"]), num(&r["height"]), r["time"].as_i64().map(iso).unwrap_or_default(), num(&r["delta"])]);
            }
            match (page["more"] == Value::Bool(true), list.last()) {
                (true, Some(l)) => after = l["height"].as_u64().zip(l["pos"].as_u64()).map(|(h, p)| (h as u32, p as u32)),
                _ => break,
            }
            if after.is_none() || list.len() < ADDR_PAGE {
                break;
            }
        }
        Ok(csv(&["txid", "height", "time_utc", "change_lepton"], rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_iso_utc() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_796_756_288), "2026-12-08T18:58:08Z");
        assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn fields_are_quoted_and_formulas_defused() {
        assert_eq!(field("a,b"), "\"a,b\"");
        assert_eq!(field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(field("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(field("-12"), "-12");
        assert_eq!(csv(&["a", "b"], vec![vec!["1".into(), "x,y".into()]]), "a,b\n1,\"x,y\"\n");
    }
}
