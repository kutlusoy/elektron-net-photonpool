use crate::api::{account_view, block_url, mode_name};
use crate::config::Mode;
use crate::diff::difficulty_from_target;
use crate::ledger;
use crate::pool::{unix_now, Pool};
use anyhow::Result;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; media-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Token bucket per client address.
pub struct Limiter {
    buckets: Mutex<HashMap<IpAddr, (f64, Instant)>>,
    capacity: f64,
    per_sec: f64,
}

impl Limiter {
    pub fn new(per_min: u32) -> Self {
        let capacity = per_min.max(1) as f64;
        Self { buckets: Mutex::new(HashMap::new()), capacity, per_sec: capacity / 60.0 }
    }

    pub fn allow(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut m = self.buckets.lock().unwrap();
        if m.len() > 50_000 {
            m.retain(|_, (_, t)| now.duration_since(*t) < Duration::from_secs(600));
        }
        let e = m.entry(ip).or_insert((self.capacity, now));
        e.0 = (e.0 + now.duration_since(e.1).as_secs_f64() * self.per_sec).min(self.capacity);
        e.1 = now;
        if e.0 >= 1.0 {
            e.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if trust_proxy {
        if let Some(ip) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).and_then(|v| v.trim().parse().ok()) {
            return ip;
        }
    }
    peer
}

#[derive(Clone)]
struct St {
    pool: Arc<Pool>,
    limiter: Arc<Limiter>,
}

#[derive(Deserialize)]
struct Limit {
    limit: Option<usize>,
    offset: Option<usize>,
}

fn data_routes() -> Router<St> {
    Router::new()
        .route("/public/v1/pool", get(pool_view))
        .route("/public/v1/blocks", get(blocks))
        .route("/public/v1/payouts", get(payouts))
        .route("/public/v1/devices", get(|State(s): State<St>| async move { Json(crate::api::devices_view(&s.pool)) }))
        .route("/public/v1/history/devices", get(|State(s): State<St>, Query(q): Query<crate::api::RangeQ>| async move { Json(crate::api::device_history_view(&s.pool, q.range.as_deref().unwrap_or("24h")).await) }))
        .route("/public/v1/history", get(|State(s): State<St>, Query(q): Query<crate::api::RangeQ>| async move { Json(crate::api::history_view(&s.pool, q.range.as_deref().unwrap_or("24h")).await) }))
        .route("/public/v1/account/:address", get(account))
        .route("/public/v1/account/:address/blocks", get(|State(s): State<St>, Path(a): Path<String>, Query(q): Query<PageQ>| async move { page(s, a, "blocks", q).await }))
        .route("/public/v1/account/:address/credits", get(|State(s): State<St>, Path(a): Path<String>, Query(q): Query<PageQ>| async move { page(s, a, "credits", q).await }))
        .route("/public/v1/account/:address/payouts", get(|State(s): State<St>, Path(a): Path<String>, Query(q): Query<PageQ>| async move { page(s, a, "payouts", q).await }))
        .route("/public/v1/engine", get(|State(s): State<St>| async move { Json(crate::api::summary_value(&s.pool, true)) }))
        .route("/public/v1/events", get(public_events))
}

/// The data API of the public page without the page itself and without the rate limit, for the operator listener (which then serves the same pages).
pub fn data_router(pool: Arc<Pool>) -> Router {
    let st = St { limiter: Arc::new(Limiter::new(u32::MAX)), pool };
    data_routes().with_state(st)
}

#[derive(Deserialize)]
struct SinceQ {
    since: Option<u64>,
}

/// Events that are fit for the public page, newer than `since` (sequence number), at most 100.
async fn public_events(State(st): State<St>, Query(q): Query<SinceQ>) -> Json<Value> {
    let since = q.since.unwrap_or(0);
    let q = st.pool.public_events.lock().unwrap();
    let events: Vec<Value> = q.iter().filter(|e| e.0 > since).rev().take(100).collect::<Vec<_>>().into_iter().rev().map(|(seq, t, lvl, msg)| json!({"seq": seq, "t": t, "lvl": lvl, "msg": msg})).collect();
    let last = q.back().map(|e| e.0).unwrap_or(0);
    Json(json!({"events": events, "last": last}))
}

pub fn router(pool: Arc<Pool>, chain: Option<Arc<crate::chain::Chain>>) -> Router {
    let st = St { limiter: Arc::new(Limiter::new(pool.cfg.public.rate_per_min)), pool: pool.clone() };
    let explorer = chain.map(|c| crate::chain::web::routes(c.clone()).merge(crate::chain::web::compat(c))).unwrap_or_default();
    Router::new()
        .merge(data_routes())
        .route("/api/pool/identity/confirm", get(identity_confirm))
        .route("/pool/identity/confirm", get(identity_confirm))
        .merge(assets(&pool.cfg.api.ui_dir, &["/", "/pool", "/engine", "/ops", "/miner.html", "/miner", "/miner/*address", "/block/*id", "/tx/*txid", "/blocks", "/mempool-block/*n", "/address/*addr", "/mining", "/graphs", "/rbf", "/difficulty", "/broadcast", "/api-docs", "/alerts"]))
        .route("/music/playlist.json", get(|State(s): State<St>| crate::music::playlist_response(crate::music::dir(&s.pool.cfg.api.music_dir, &s.pool.cfg.api.ui_dir))))
        .nest_service("/music", crate::music::files(crate::music::dir(&pool.cfg.api.music_dir, &pool.cfg.api.ui_dir)))
        .with_state(st.clone())
        .merge(explorer)
        .layer(middleware::from_fn_with_state(st, guard))
}

pub async fn serve(pool: Arc<Pool>, chain: Option<Arc<crate::chain::Chain>>) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(&pool.cfg.public.listen).await?;
    pool.event("info", format!("public pool page on {}", pool.cfg.public.listen));
    axum::serve(listener, router(pool, chain).into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

/// Paths that count against the per-IP request limit: the data APIs, not the pool identity callback of the registry.
pub fn rate_limited(path: &str) -> bool {
    path.starts_with("/public/v1/") || path.starts_with("/explorer/v1/") || (path.starts_with("/api/") && !path.starts_with("/api/pool/"))
}

async fn guard(State(st): State<St>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next) -> Response {
    let ip = client_ip(peer.ip(), req.headers(), st.pool.cfg.public.trust_proxy);
    // only the data API is rate limited: a page view fetches about ten static files, and the music streams in ranges
    let limited = rate_limited(req.uri().path());
    let mut resp = if !limited || st.limiter.allow(ip) {
        next.run(req).await
    } else {
        let mut r = (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
        r
    };
    harden(&mut resp);
    resp
}

/// Security and cache headers of every answer of a public listener.
pub fn harden(resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("public, max-age=5"));
}

/// Static files of the web UI that a public listener serves (explicit list: the operator script ops.js is never among them).
const ASSETS: &[(&str, &str, &str)] = &[
    ("/style.css", "style.css", "text/css; charset=utf-8"),
    ("/explorer.css", "explorer.css", "text/css; charset=utf-8"),
    ("/common.js", "common.js", "text/javascript; charset=utf-8"),
    ("/music.js", "music.js", "text/javascript; charset=utf-8"),
    ("/charts.js", "charts.js", "text/javascript; charset=utf-8"),
    ("/depth.js", "depth.js", "text/javascript; charset=utf-8"),
    ("/public.js", "public.js", "text/javascript; charset=utf-8"),
    ("/scene3d.js", "scene3d.js", "text/javascript; charset=utf-8"),
    ("/vendor/three.min.js", "vendor/three.min.js", "text/javascript; charset=utf-8"),
    ("/flow.js", "flow.js", "text/javascript; charset=utf-8"),
    ("/engine.js", "engine.js", "text/javascript; charset=utf-8"),
    ("/stats.js", "stats.js", "text/javascript; charset=utf-8"),
    ("/spa.js", "spa.js", "text/javascript; charset=utf-8"),
    ("/miner.js", "miner.js", "text/javascript; charset=utf-8"),
    ("/explorer.js", "explorer.js", "text/javascript; charset=utf-8"),
    ("/blocks.js", "blocks.js", "text/javascript; charset=utf-8"),
    ("/apidocs.js", "apidocs.js", "text/javascript; charset=utf-8"),
    ("/alerts.js", "alerts.js", "text/javascript; charset=utf-8"),
    ("/graphs.js", "graphs.js", "text/javascript; charset=utf-8"),
    ("/treemap.js", "treemap.js", "text/javascript; charset=utf-8"),
    ("/i18n.js", "i18n.js", "text/javascript; charset=utf-8"),
    ("/prefs.js", "prefs.js", "text/javascript; charset=utf-8"),
    ("/lang/de.js", "lang/de.js", "text/javascript; charset=utf-8"),
    ("/lang/tr.js", "lang/tr.js", "text/javascript; charset=utf-8"),
    ("/lang/es.js", "lang/es.js", "text/javascript; charset=utf-8"),
    ("/lang/fr.js", "lang/fr.js", "text/javascript; charset=utf-8"),
    ("/lang/it.js", "lang/it.js", "text/javascript; charset=utf-8"),
    ("/lang/pt.js", "lang/pt.js", "text/javascript; charset=utf-8"),
    ("/lang/nl.js", "lang/nl.js", "text/javascript; charset=utf-8"),
    ("/lang/pl.js", "lang/pl.js", "text/javascript; charset=utf-8"),
    ("/lang/ru.js", "lang/ru.js", "text/javascript; charset=utf-8"),
    ("/lang/sv.js", "lang/sv.js", "text/javascript; charset=utf-8"),
    ("/lang/el.js", "lang/el.js", "text/javascript; charset=utf-8"),
    ("/llms.txt", "llms.txt", "text/plain; charset=utf-8"),
    ("/robots.txt", "robots.txt", "text/plain; charset=utf-8"),
    ("/favicon.ico", "favicon.ico", "image/x-icon"),
];

/// The static files plus the given view paths, which all answer with the page shell (index.html).
pub fn assets<S: Clone + Send + Sync + 'static>(ui_dir: &str, pages: &[&str]) -> Router<S> {
    let dir: Arc<str> = Arc::from(ui_dir);
    let mut r = Router::new();
    for (path, name, ctype) in ASSETS.iter().copied().chain(pages.iter().map(|p| (*p, "index.html", "text/html; charset=utf-8"))) {
        let dir = dir.clone();
        r = r.route(path, get(move || { let dir = dir.clone(); async move { serve_file(&dir, name, ctype).await } }));
    }
    r
}

#[derive(serde::Deserialize)]
struct ConfirmQ { #[serde(rename = "blockHash")] block_hash: Option<String> }

/// The explorer's call back: true only for a block this pool itself found in the last 30 minutes.
async fn identity_confirm(State(s): State<St>, Query(q): Query<ConfirmQ>) -> Json<Value> {
    let r = &s.pool.registry;
    let ok = q.block_hash.as_deref().map(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) && r.confirmed(h)).unwrap_or(false);
    Json(json!({"confirmed": ok, "name": if ok { Some(r.name.clone()) } else { None }, "url": if ok && !r.url.is_empty() { Some(r.url.clone()) } else { None }}))
}

async fn serve_file(dir: &str, name: &str, ctype: &'static str) -> Response {
    match tokio::fs::read(std::path::Path::new(dir).join(name)).await {
        Ok(b) => ([(header::CONTENT_TYPE, ctype)], b).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn mask(a: &str) -> String {
    if a.len() > 14 {
        format!("{}..{}", &a[..6], &a[a.len() - 4..])
    } else {
        a.to_string()
    }
}

fn port_of(listen: &str) -> u64 {
    listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0)
}

async fn pool_view(State(st): State<St>) -> Json<Value> {
    let p = &st.pool;
    let epoch = p.epoch.borrow().clone();
    let (height, tip, tip_time, net_diff) = match &epoch {
        Some(e) => (e.height, e.tip_hex.clone(), e.started_unix, e.candidates.first().map(|c| difficulty_from_target(&c.target)).unwrap_or(0.0)),
        None => (0, String::new(), unix_now(), 0.0),
    };
    let day_ago = unix_now() as i64 - 86_400;
    let (found24h, by_status, block_total, payout_total) = p.ledger.call(move |c| Ok((ledger::blocks_since(c, day_ago)?, ledger::blocks_by_status(c)?, ledger::block_count(c)?, ledger::payout_count(c)?))).await.unwrap_or_default();
    let (hashrate, workers, online) = {
        let l = p.live.lock().unwrap();
        (json!({"now": l.hashrate, "m1": l.m1, "h1": l.h1, "hist": l.hist.iter().copied().collect::<Vec<_>>()}), l.total, l.online)
    };
    let modes: Vec<Value> = [Mode::Solo, Mode::Pplns, Mode::Pps]
        .iter()
        .filter(|m| p.cfg.payout.offers(**m))
        .map(|m| json!({"mode": m.as_str(), "fee": p.cfg.payout.fee(*m), "available": p.mode_available(*m).is_ok()}))
        .collect();
    let ports: Vec<Value> = p.cfg.stratum_ports().iter().map(|x| json!({"port": port_of(&x.listen), "mode": x.mode.as_str(), "override": x.allow_override})).collect();
    Json(json!({
        "name": p.cfg.public.name, "version": crate::version::POOL, "release": crate::version::release(), "network": p.cfg.pool.network, "explorerUrl": p.cfg.api.explorer_url,
        "uptime": p.started.elapsed().as_secs_f64(),
        "stratum": {"host": p.cfg.public.stratum_host, "ports": ports},
        "blocksTotal": block_total, "payoutsTotal": payout_total,
        "payout": {"dryRun": p.cfg.payout.dry_run, "wallet": p.wallet.is_some(), "intervalSecs": p.cfg.payout.interval_secs, "nextRunAt": p.next_payout_at.load(Ordering::Relaxed), "lastRunAt": p.last_payout_at.load(Ordering::Relaxed)},
        "modes": modes, "minPayoutLeptons": p.cfg.payout.min_payout_leptons, "pplnsWindowFactor": p.cfg.payout.pplns.window_factor,
        "hashrate": hashrate, "miners": {"online": online, "workers": workers},
        "found24h": found24h, "blocks": by_status.into_iter().collect::<HashMap<_, _>>(),
        "node": {"height": height, "tip": tip, "tipTime": tip_time}, "networkDifficulty": net_diff,
        "connected": p.stats.connected.load(Ordering::Relaxed),
    }))
}

async fn blocks(State(st): State<St>, Query(q): Query<Limit>) -> Json<Value> {
    let p = &st.pool;
    let (n, off) = (q.limit.unwrap_or(12).min(50) as i64, q.offset.unwrap_or(0).min(10_000_000) as i64);
    let rows = p.ledger.call(move |c| ledger::blocks_page(c, off, n)).await.unwrap_or_default();
    let base = &p.cfg.api.explorer_url;
    Json(Value::Array(
        rows.into_iter()
            .map(|b| {
                let mut v = json!({"height": b.height, "hash": b.hash, "time": b.found_at, "mode": mode_name(b.mode), "status": b.status, "finder": mask(&b.account)});
                if let Some(u) = block_url(base, &b.hash) {
                    v["url"] = json!(u);
                }
                v
            })
            .collect(),
    ))
}

async fn payouts(State(st): State<St>, Query(q): Query<Limit>) -> Json<Value> {
    let (n, off) = (q.limit.unwrap_or(10).min(50) as i64, q.offset.unwrap_or(0).min(10_000_000) as i64);
    let rows = st.pool.ledger.call(move |c| ledger::payouts_page(c, off, n)).await.unwrap_or_default();
    Json(Value::Array(rows.into_iter().map(|r| json!({"time": r.created_at, "txid": r.txid, "amount": r.amount, "status": r.status})).collect()))
}

#[derive(serde::Deserialize)]
struct PageQ { offset: Option<i64>, limit: Option<i64> }

async fn page(st: St, address: String, kind: &str, q: PageQ) -> Response {
    match crate::api::account_page(&st.pool, &address, kind, q.offset.unwrap_or(0), q.limit.unwrap_or(20)).await {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::BAD_REQUEST, "invalid address").into_response(),
    }
}

async fn account(State(st): State<St>, Path(address): Path<String>) -> Response {
    match account_view(&st.pool, &address).await {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::BAD_REQUEST, "invalid address").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_allows_the_burst_then_blocks() {
        let l = Limiter::new(5);
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        assert_eq!((0..8).filter(|_| l.allow(ip)).count(), 5);
        assert!(l.allow("10.0.0.2".parse().unwrap()), "other clients have their own bucket");
    }

    #[test]
    fn forwarded_address_is_only_used_behind_a_trusted_proxy() {
        let peer: IpAddr = "10.0.0.9".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.7, 10.0.0.9"));
        assert_eq!(client_ip(peer, &h, false), peer);
        assert_eq!(client_ip(peer, &h, true), "203.0.113.7".parse::<IpAddr>().unwrap());
        h.insert("x-forwarded-for", HeaderValue::from_static("garbage"));
        assert_eq!(client_ip(peer, &h, true), peer);
    }

    #[test]
    fn addresses_are_masked() {
        assert_eq!(mask("rbe1qabcdefghijklmnopqrstuvwxyz"), "rbe1qa..wxyz");
        assert_eq!(mask("short"), "short");
    }
}
