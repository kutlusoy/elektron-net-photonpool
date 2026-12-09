//! Pool names for blocks through the Elektron Net registry: syncs `pools.txt`, takes block reports from pools and attributes a block
//! only after the pool itself confirmed it on its registered url (`/api/pool/identity/confirm`). The url never comes from the caller.
use super::Chain;
use crate::registry::{http_client, parse_pools, send, HttpClient};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Method, Request};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(15 * 60);
const TIMEOUT: Duration = Duration::from_secs(5);
const PENDING_MAX: usize = 256;
const PENDING_TTL: Duration = Duration::from_secs(30 * 60);
const KNOWN_MAX: i64 = 100_000;

pub struct Pools {
    client: HttpClient,
    base: String,
    pub enabled: bool,
    cache: Option<PathBuf>,
    list: RwLock<HashMap<String, String>>,
    names: RwLock<HashMap<String, String>>,
    own: RwLock<HashMap<String, String>>,
    pending: Mutex<Vec<(String, String, Instant)>>,
}

#[derive(Debug, PartialEq)]
pub enum ReportError {
    Bad(&'static str),
    Unknown,
    Off,
}

impl Pools {
    pub fn new(cfg: &crate::config::Config) -> Self {
        let base = cfg.registry.url.trim().trim_end_matches('/').to_string();
        let cache = (!cfg.explorer.db_path.is_empty()).then(|| std::path::Path::new(&cfg.explorer.db_path).with_file_name("pools-registry.txt"));
        Self { client: http_client(), base, enabled: cfg.explorer.pool_names, cache, list: RwLock::default(), names: RwLock::default(), own: RwLock::default(), pending: Mutex::default() }
    }

    pub fn name_of(&self, hash: &str) -> Option<String> {
        self.names.read().unwrap().get(hash).cloned().or_else(|| self.own.read().unwrap().get(hash).cloned())
    }

    /// Blocks found by the pool running in this process need no registry: its own ledger names them.
    pub fn set_own(&self, name: &str, hashes: impl Iterator<Item = String>) {
        let mut m = self.own.write().unwrap();
        for h in hashes {
            m.insert(h.to_ascii_lowercase(), name.to_string());
        }
    }

    pub fn pool_count(&self) -> usize {
        self.list.read().unwrap().len()
    }

    fn load(&self, text: &str) -> usize {
        let map: HashMap<String, String> = parse_pools(text).into_iter().map(|(_, n, u)| (n, u.trim_end_matches('/').to_string())).collect();
        let n = map.len();
        if n > 0 {
            *self.list.write().unwrap() = map;
        }
        n
    }

    async fn refresh(&self) -> anyhow::Result<usize> {
        let req = Request::builder().method(Method::GET).uri(format!("{}/pools.txt", self.base)).header("user-agent", "photond").body(Full::new(Bytes::new()))?;
        let text = String::from_utf8(send(&self.client, req, TIMEOUT).await?)?;
        let n = self.load(&text);
        // an error page or an empty file never replaces a good list
        if n == 0 {
            anyhow::bail!("no entries in the answer");
        }
        if let Some(c) = &self.cache {
            let _ = std::fs::write(c, text);
        }
        Ok(n)
    }

    /// True when the pool registered under `name` confirms the block on its own url.
    async fn confirmed(&self, name: &str, hash: &str) -> bool {
        let Some(url) = self.list.read().unwrap().get(name).cloned() else { return false };
        let Ok(req) = Request::builder().method(Method::GET).uri(format!("{url}/api/pool/identity/confirm?blockHash={hash}")).header("user-agent", "photond").body(Full::new(Bytes::new())) else { return false };
        let Ok(body) = send(&self.client, req, TIMEOUT).await else { return false };
        serde_json::from_slice::<Value>(&body).map(|v| v["confirmed"].as_bool() == Some(true)).unwrap_or(false)
    }

    fn queue(&self, name: &str, hash: &str) {
        let mut p = self.pending.lock().unwrap();
        p.retain(|e| e.2.elapsed() < PENDING_TTL);
        if p.len() < PENDING_MAX && !p.iter().any(|e| e.1 == hash) {
            p.push((name.to_string(), hash.to_string(), Instant::now()));
        }
    }
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Chain {
    pub fn name_own_blocks(&self, name: &str, hashes: impl Iterator<Item = String>) {
        self.pools.set_own(name, hashes);
    }

    /// Handles one report: Ok(true) attributed, Ok(false) not (yet) attributed.
    pub async fn pool_report(&self, name: &str, hash: &str) -> Result<bool, ReportError> {
        let name = name.trim();
        if name.is_empty() || name.len() > 100 || !is_hash(hash) {
            return Err(ReportError::Bad("name and a 64 character blockHash are required"));
        }
        if !self.pools.enabled || self.store.is_none() {
            return Err(ReportError::Off);
        }
        if !self.pools.list.read().unwrap().contains_key(name) {
            return Err(ReportError::Unknown);
        }
        let hash = hash.to_ascii_lowercase();
        if self.pools.name_of(&hash).is_some() {
            return Ok(true);
        }
        if !self.node_has(&hash).await {
            self.pools.queue(name, &hash);
            return Ok(false);
        }
        Ok(self.attribute(name, &hash).await)
    }

    async fn node_has(&self, hash: &str) -> bool {
        self.rpc("getblockheader", json!([hash, true])).await.map(|h| h["confirmations"].as_i64().unwrap_or(-1) >= 0).unwrap_or(false)
    }

    async fn attribute(&self, name: &str, hash: &str) -> bool {
        if !self.pools.confirmed(name, hash).await {
            return false;
        }
        let (n, h) = (name.to_string(), hash.to_string());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        if self.store_call(move |s| s.set_pool(&h, &n, now)).await.is_err() {
            return false;
        }
        self.pools.names.write().unwrap().insert(hash.to_string(), name.to_string());
        true
    }

    /// Keeps the pool list fresh and retries reports for blocks the node did not know yet.
    pub async fn pools_run(self: Arc<Self>) {
        if !self.pools.enabled || self.store.is_none() {
            return;
        }
        if let Some(Ok(t)) = self.pools.cache.as_ref().map(std::fs::read_to_string) {
            self.pools.load(&t);
        }
        if let Ok(rows) = self.store_call(|s| s.pools(KNOWN_MAX)).await {
            self.pools.names.write().unwrap().extend(rows);
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                match me.pools.refresh().await {
                    Ok(n) => tracing::info!("explorer: {n} pools listed in the registry"),
                    Err(e) => tracing::warn!("explorer: could not refresh {}/pools.txt: {e}", me.pools.base),
                }
                tokio::time::sleep(POLL).await;
            }
        });
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let due: Vec<(String, String)> = {
                let mut p = self.pools.pending.lock().unwrap();
                p.retain(|e| e.2.elapsed() < PENDING_TTL);
                p.iter().map(|e| (e.0.clone(), e.1.clone())).collect()
            };
            for (name, hash) in due {
                if self.node_has(&hash).await {
                    self.pools.pending.lock().unwrap().retain(|e| e.1 != hash);
                    self.attribute(&name, &hash).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn fake_pool(confirm: bool) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let body = format!("{{\"confirmed\":{confirm}}}");
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    fn pools() -> Pools {
        let cfg: crate::config::Config = toml::from_str("[node]\nrpc_url = \"x\"\nauth = \"y\"\n[pool]\nnetwork = \"mainnet\"\n").unwrap();
        Pools::new(&cfg)
    }

    #[test]
    fn the_list_needs_three_fields_and_a_bad_file_keeps_the_old_list() {
        let p = pools();
        assert_eq!(p.load("\"PPLNS\", \"A Pool\", \"https://a.example/\";\n\"SOLO\", \"B\";\nnoise\n"), 1);
        assert_eq!(p.list.read().unwrap().get("A Pool").map(String::as_str), Some("https://a.example"));
        assert_eq!(p.load("<html>error</html>"), 0);
        assert_eq!(p.pool_count(), 1);
    }

    #[tokio::test]
    async fn only_the_registered_url_decides_and_only_true_confirms() {
        let p = pools();
        let yes = fake_pool(true).await;
        let no = fake_pool(false).await;
        p.load(&format!("\"PPLNS\", \"Yes\", \"{yes}\";\n\"SOLO\", \"No\", \"{no}\";\n"));
        let hash = "ab".repeat(32);
        assert!(p.confirmed("Yes", &hash).await);
        assert!(!p.confirmed("No", &hash).await);
        assert!(!p.confirmed("Unlisted", &hash).await);
        p.queue("Yes", &hash);
        p.queue("Yes", &hash);
        assert_eq!(p.pending.lock().unwrap().len(), 1);
    }

    #[test]
    fn hashes_are_64_hex_characters() {
        assert!(is_hash(&"aB".repeat(32)));
        assert!(!is_hash("abc"));
        assert!(!is_hash(&"zz".repeat(32)));
    }
}
