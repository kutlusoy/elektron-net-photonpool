//! Series for the graphs and the miner ranking, read from the store.

use super::detail::DetailError;
use super::Chain;
use serde_json::{json, Value};

type Res<T> = Result<T, DetailError>;

/// Buckets a graph is drawn from.
const POINTS: i64 = 120;

/// Seconds a range reaches back; `None` for "all".
fn range_secs(r: &str) -> Result<Option<i64>, DetailError> {
    Ok(match r {
        "6h" => Some(6 * 3600),
        "1d" => Some(86_400),
        "7d" => Some(7 * 86_400),
        "30d" => Some(30 * 86_400),
        "all" => None,
        _ => return Err(DetailError::Bad("range is one of 6h, 1d, 7d, 30d, all")),
    })
}

/// Start of the range and the bucket width in seconds (at least one block interval).
pub fn window(range: &str, now: i64, first: Option<i64>) -> Result<(i64, i64), DetailError> {
    let from = match range_secs(range)? {
        Some(s) => now - s,
        None => first.unwrap_or(now - 86_400).min(now - 3600),
    };
    Ok((from, ((now - from) / POINTS).max(60)))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Chain {
    pub async fn graphs(&self, range: &str) -> Res<Value> {
        self.need_store()?;
        let first = self.store_call(|s| s.first_time()).await?;
        let (from, step) = window(range, now(), first)?;
        let points = self.store_call(move |s| s.graph(from, step)).await?;
        Ok(json!({"range": range, "from": from, "step": step, "points": points}))
    }

    pub async fn mempool_graph(&self, range: &str) -> Res<Value> {
        self.need_store()?;
        let (from, step) = window(range, now(), None)?;
        let points = self.store_call(move |s| s.mempool_graph(from, step)).await?;
        Ok(json!({"range": range, "from": from, "step": step, "points": points}))
    }

    /// Blocks per miner in a range and the figures the mining page shows next to them.
    pub async fn mining(&self, range: &str) -> Res<Value> {
        self.need_store()?;
        let first = self.store_call(|s| s.first_time()).await?;
        let (from, _) = window(range, now(), first)?;
        let (total, miners) = self.store_call(move |s| s.miners(from)).await?;
        Ok(json!({"range": range, "from": from, "total": total, "miners": miners}))
    }

    fn need_store(&self) -> Res<()> {
        if self.store.is_none() {
            return Err(DetailError::Bad("the history store is switched off"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_has_about_120_buckets_and_never_less_than_a_minute() {
        assert_eq!(window("1d", 1_000_000, None).unwrap(), (1_000_000 - 86_400, 720));
        assert_eq!(window("6h", 1_000_000, None).unwrap().1, 180);
        assert_eq!(window("30d", 10_000_000, None).unwrap().1, 21_600);
        // "all" starts at the oldest block, but not closer than an hour
        assert_eq!(window("all", 1_000_000, Some(400_000)).unwrap(), (400_000, 5_000));
        assert_eq!(window("all", 1_000_000, Some(999_999)).unwrap(), (1_000_000 - 3600, 60));
        assert!(window("2y", 1, None).is_err());
    }
}
