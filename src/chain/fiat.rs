//! Fiat display: the price of one ELEK in a currency, either fixed by the operator or read from a JSON url. The explorer only shows it;
//! nothing in the node or the pool depends on it.
use super::Chain;
use crate::registry::{http_client, send, HttpClient};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Method, Request};
use serde_json::Value;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(10);
/// A fetched rate older than this is no longer shown (a fixed rate never expires).
const STALE_SECS: u64 = 6 * 3600;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quote {
    pub rate: f64,
    /// Unix time of the fetch, 0 for a fixed rate.
    pub time: u64,
}

pub struct Fiat {
    client: HttpClient,
    pub currency: String,
    url: String,
    path: String,
    refresh: Duration,
    fixed: f64,
    quote: RwLock<Option<Quote>>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A usable rate: finite, positive and not absurd.
fn sane(r: f64) -> Option<f64> {
    (r.is_finite() && r > 0.0 && r < 1e12).then_some(r)
}

/// The number at `path` (keys and array indexes separated by dots; empty path: the document itself). Strings with a number count too.
pub fn extract(doc: &Value, path: &str) -> Option<f64> {
    let mut v = doc;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        v = match v {
            Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
            _ => v.get(part)?,
        };
    }
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

impl Fiat {
    pub fn new(cfg: &crate::config::ExplorerCfg) -> Self {
        let currency: String = cfg.fiat_currency.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
        let fixed = sane(cfg.fiat_rate).unwrap_or(0.0);
        let on = !currency.is_empty() && (fixed > 0.0 || !cfg.fiat_url.trim().is_empty());
        Self {
            client: http_client(),
            currency: if on { currency } else { String::new() },
            url: cfg.fiat_url.trim().to_string(),
            path: cfg.fiat_path.trim().to_string(),
            refresh: Duration::from_secs(cfg.fiat_refresh_secs.max(60)),
            fixed,
            quote: RwLock::new((on && fixed > 0.0).then_some(Quote { rate: fixed, time: 0 })),
        }
    }

    pub fn enabled(&self) -> bool {
        !self.currency.is_empty()
    }

    /// The rate to show now, if there is a current one.
    pub fn quote(&self) -> Option<Quote> {
        let q = (*self.quote.read().unwrap())?;
        (q.time == 0 || now().saturating_sub(q.time) < STALE_SECS).then_some(q)
    }

    async fn fetch(&self) -> anyhow::Result<f64> {
        let req = Request::builder().method(Method::GET).uri(&self.url).header("user-agent", "photond").header("accept", "application/json").body(Full::new(Bytes::new()))?;
        let doc: Value = serde_json::from_slice(&send(&self.client, req, TIMEOUT).await?)?;
        extract(&doc, &self.path).and_then(sane).ok_or_else(|| anyhow::anyhow!("no usable rate at '{}'", self.path))
    }
}

impl Chain {
    /// Keeps the rate of `[explorer] fiat_url` fresh; with a fixed rate only, or without fiat, it returns at once.
    pub async fn fiat_run(self: Arc<Self>) {
        let f = &self.fiat;
        if !f.enabled() || f.url.is_empty() {
            return;
        }
        loop {
            match f.fetch().await {
                Ok(rate) => *f.quote.write().unwrap() = Some(Quote { rate, time: now() }),
                Err(e) => {
                    tracing::warn!("fiat rate: {e:#}");
                    if f.quote.read().unwrap().map_or(false, |q| q.time != 0) && f.quote().is_none() {
                        *f.quote.write().unwrap() = (f.fixed > 0.0).then_some(Quote { rate: f.fixed, time: 0 });
                    }
                }
            }
            tokio::time::sleep(f.refresh).await;
        }
    }

    pub fn fiat_view(&self) -> Value {
        match (self.fiat.enabled(), self.fiat.quote()) {
            (true, Some(q)) => serde_json::json!({"currency": self.fiat.currency, "rate": q.rate, "time": q.time}),
            _ => Value::Null,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rate_is_found_by_path() {
        let doc = json!({"data": {"price": "0.0123"}, "list": [{"p": 2.5}], "n": 4});
        assert_eq!(extract(&doc, "data.price"), Some(0.0123));
        assert_eq!(extract(&doc, "list.0.p"), Some(2.5));
        assert_eq!(extract(&json!(1.5), ""), Some(1.5));
        assert_eq!(extract(&doc, "data.none"), None);
        assert_eq!(extract(&doc, "list.x"), None);
        assert_eq!(extract(&doc, "data"), None);
    }

    #[test]
    fn insane_rates_are_refused() {
        assert_eq!(sane(0.0), None);
        assert_eq!(sane(-1.0), None);
        assert_eq!(sane(f64::NAN), None);
        assert_eq!(sane(f64::INFINITY), None);
        assert_eq!(sane(1e13), None);
        assert_eq!(sane(0.5), Some(0.5));
    }

    fn cfg(cur: &str, rate: f64, url: &str) -> crate::config::ExplorerCfg {
        let mut c = crate::config::ExplorerCfg::default();
        c.fiat_currency = cur.into();
        c.fiat_rate = rate;
        c.fiat_url = url.into();
        c
    }

    #[test]
    fn fiat_is_on_only_with_currency_and_a_source() {
        assert!(!Fiat::new(&cfg("", 1.0, "")).enabled());
        assert!(!Fiat::new(&cfg("usd", 0.0, "")).enabled());
        let f = Fiat::new(&cfg("usd", 0.25, ""));
        assert!(f.enabled());
        assert_eq!(f.currency, "USD");
        assert_eq!(f.quote(), Some(Quote { rate: 0.25, time: 0 }));
        let u = Fiat::new(&cfg("eur", 0.0, "http://x/p"));
        assert!(u.enabled() && u.quote().is_none());
    }
}
