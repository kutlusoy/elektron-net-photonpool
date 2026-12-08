//! Read-only HTTP side of the explorer: the `/explorer/v1/` API and, for the service mode "mempool", the public listener with the web UI.

use super::detail::DetailError;
use super::{Chain, Content, Snapshot};
use crate::config::Config;
use crate::public::{client_ip, harden, Limiter};
use anyhow::Result;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::WatchStream;

/// Open event streams at most; further requests get 503 until one closes.
const MAX_STREAMS: usize = 1000;

pub fn routes(chain: Arc<Chain>) -> Router {
    Router::new()
        .route("/explorer/v1/info", get(|State(c): State<Arc<Chain>>| async move { Json(info_view(&c, &c.snapshot().c)) }))
        .route("/explorer/v1/mempool", get(|State(c): State<Arc<Chain>>| async move { Json(mempool_view(&c.snapshot().c)) }))
        .route("/explorer/v1/mempool/blocks", get(|State(c): State<Arc<Chain>>| async move { Json(projected_view(&c.snapshot().c)) }))
        .route("/explorer/v1/mempool/blocks/:n", get(|State(c): State<Arc<Chain>>, Path(n): Path<usize>| async move { cells_view(&c.snapshot().c, n) }))
        .route("/explorer/v1/blocks/:height", get(|State(c): State<Arc<Chain>>, Path(h): Path<u32>| async move { Json(Value::Array(c.blocks_from(h).await.iter().map(|b| block_json(&c, b)).collect())) }))
        .route("/explorer/v1/blocks", get(|State(c): State<Arc<Chain>>| async move { Json(recent_view(&c, &c.snapshot().c)) }))
        .route("/explorer/v1/difficulty", get(|State(c): State<Arc<Chain>>| async move { Json(difficulty_view(&c.snapshot().c)) }))
        .route("/explorer/v1/fees", get(|State(c): State<Arc<Chain>>| async move { Json(fees_view(&c.snapshot().c)) }))
        .route("/explorer/v1/block/:id", get(|State(c): State<Arc<Chain>>, Path(id): Path<String>| async move { reply(c.block(&id).await) }))
        .route("/explorer/v1/block/:id/txs", get(|State(c): State<Arc<Chain>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            reply(c.block_txs(&id, q.get("start").and_then(|s| s.parse().ok()).unwrap_or(0)).await)
        }))
        .route("/explorer/v1/tx/:txid", get(|State(c): State<Arc<Chain>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            reply(c.tx(&id, q.get("block").map(String::as_str)).await)
        }))
        .route("/explorer/v1/search", get(|State(c): State<Arc<Chain>>, Query(q): Query<HashMap<String, String>>| async move {
            reply(c.search(q.get("q").map(String::as_str).unwrap_or("")).await)
        }))
        .route("/explorer/v1/address/:addr", get(|State(c): State<Arc<Chain>>, Path(a): Path<String>| async move { reply(c.address(&a).await) }))
        .route("/explorer/v1/address/:addr/txs", get(|State(c): State<Arc<Chain>>, Path(a): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            let after = q.get("after").and_then(|s| s.split_once(':')).and_then(|(h, p)| Some((h.parse().ok()?, p.parse().ok()?)));
            reply(c.address_txs(&a, after).await)
        }))
        .route("/explorer/v1/address/:addr/check", get(|State(c): State<Arc<Chain>>, Path(a): Path<String>| async move { reply(c.address_check(&a).await) }))
        .route("/explorer/v1/address/:addr/utxos", get(|State(c): State<Arc<Chain>>, Path(a): Path<String>| async move { reply(c.address_utxos(&a).await) }))
        .route("/explorer/v1/graphs", get(|State(c): State<Arc<Chain>>, Query(q): Query<HashMap<String, String>>| async move { reply(c.graphs(q.get("range").map(String::as_str).unwrap_or("1d")).await) }))
        .route("/explorer/v1/graphs/mempool", get(|State(c): State<Arc<Chain>>, Query(q): Query<HashMap<String, String>>| async move { reply(c.mempool_graph(q.get("range").map(String::as_str).unwrap_or("1d")).await) }))
        .route("/explorer/v1/mining", get(|State(c): State<Arc<Chain>>, Query(q): Query<HashMap<String, String>>| async move { reply(c.mining(q.get("range").map(String::as_str).unwrap_or("1d")).await) }))
        .route("/explorer/v1/difficulty/history", get(|State(c): State<Arc<Chain>>| async move { Json(c.difficulty_history().await) }))
        .route("/explorer/v1/rbf", get(|State(c): State<Arc<Chain>>| async move { Json(c.replaced().await) }))
        .route("/explorer/v1/chaintips", get(|State(c): State<Arc<Chain>>| async move { Json(c.chain_tips().await) }))
        .route("/explorer/v1/pq/blocks", get(|State(c): State<Arc<Chain>>, Query(q): Query<HashMap<String, String>>| async move {
            let from = q.get("from").and_then(|s| s.parse().ok()).unwrap_or_else(|| c.snapshot().c.tip.height.saturating_sub(60));
            Json(c.pq_blocks(from).await)
        }))
        .route("/api/v1/pool-registry/report", post(pool_report))
        .merge(compat_routes())
        .route("/explorer/v1/fiat", get(|State(c): State<Arc<Chain>>| async move { Json(c.fiat_view()) }))
        .route("/explorer/v1/tx", post(broadcast))
        .route("/explorer/v1/events", get(events))
        .with_state(chain)
}

/// A lookup result as JSON; the node's own error text stays in the log.
fn reply(r: Result<Value, DetailError>) -> Response {
    let (status, msg) = match r {
        Ok(v) => return Json(v).into_response(),
        Err(DetailError::Bad(m)) => (StatusCode::BAD_REQUEST, m.to_string()),
        Err(DetailError::NotFound) => (StatusCode::NOT_FOUND, "not found".to_string()),
        Err(DetailError::Pruned) => (StatusCode::GONE, "the node has pruned this block".to_string()),
        Err(DetailError::Node(e)) => {
            tracing::warn!("explorer lookup failed: {e:#}");
            (StatusCode::BAD_GATEWAY, "the node does not answer".to_string())
        }
    };
    (status, Json(json!({"error": msg}))).into_response()
}

fn info_view(c: &Chain, s: &Content) -> Value {
    json!({
        "modules": if c.pool { json!(["pool", "explorer"]) } else { json!(["explorer"]) },
        "service": c.service, "name": c.name, "network": c.network, "chain": s.chain, "release": crate::version::release(),
        "connected": s.connected, "syncing": s.syncing,
        "tip": {"height": s.tip.height, "hash": s.tip.hash, "time": s.tip.time},
        "pruneDepth": super::prune_depth(&c.network), "retentionFromHeight": Chain::retention_from(&c.network, s), "minDifficultyRule": super::min_difficulty_rule(&c.network),
        "index": index_view(c),
        "broadcast": c.cfg.broadcast,
        "fiat": c.fiat_view(),
        "poolNames": {"enabled": c.pools.enabled, "pools": c.pools.pool_count()},
        "pq": {"activationHeight": c.cfg.pq_activation_height, "confirmations": super::PQ_CONFIRMATIONS, "active": c.pq_active(s.tip.height)},
    })
}

fn index_view(c: &Chain) -> Value {
    let st = c.index_state();
    json!({"addresses": c.has_address_index(), "from": st.low, "to": st.high, "percent": st.percent(), "complete": st.complete()})
}

fn mempool_view(s: &Content) -> Value {
    let m = &s.mempool;
    json!({
        "count": m.count, "vsize": m.vsize, "totalFees": m.total_fees, "minFee": m.min_fee, "histogramAt": m.histogram_at,
        "histogram": m.histogram.iter().map(|b| json!({"fee": b.fee, "vsize": b.vsize, "count": b.count})).collect::<Vec<_>>(),
    })
}

fn projected_view(s: &Content) -> Value {
    let max = super::model::BLOCK_WEIGHT;
    let blocks: Vec<Value> = s.mempool.projected.iter().map(|b| {
        json!({"nTx": b.n_tx, "weight": b.weight, "fill": b.weight as f64 / max as f64, "totalFees": b.fees, "medianFee": b.median, "feeRange": [b.low, b.high]})
    }).collect();
    let r = &s.mempool.rest;
    json!({"maxWeight": max, "blocks": blocks, "rest": {"nTx": r.n_tx, "weight": r.weight, "totalFees": r.fees}})
}

fn block_json(c: &Chain, b: &super::BlockInfo) -> Value {
    let max = super::model::BLOCK_WEIGHT + 8_000;
    json!({"height": b.height, "hash": b.hash, "time": b.time, "nTx": b.txs, "size": b.size, "weight": b.weight, "fill": b.weight as f64 / max as f64,
           "totalFees": b.fees, "subsidy": b.subsidy, "medianFee": b.median, "feeRange": [b.low, b.high], "pool": c.pools.name_of(&b.hash)})
}

fn recent_view(c: &Chain, s: &Content) -> Value {
    Value::Array(s.recent.iter().rev().map(|b| block_json(c, b)).collect())
}

/// A pool reports a block it found; the answer follows the registry protocol (400 bad payload, 404 unknown pool, 503 off, else `attributed`).
async fn pool_report(State(c): State<Arc<Chain>>, body: axum::body::Bytes) -> Response {
    use super::pools::ReportError;
    let v: Value = serde_json::from_slice(&body[..body.len().min(4096)]).unwrap_or(Value::Null);
    let (name, hash) = (v["name"].as_str().unwrap_or(""), v["blockHash"].as_str().unwrap_or(""));
    match c.pool_report(name, hash).await {
        Ok(attributed) => Json(json!({"attributed": attributed})).into_response(),
        Err(ReportError::Bad(m)) => (StatusCode::BAD_REQUEST, Json(json!({"error": m}))).into_response(),
        Err(ReportError::Unknown) => (StatusCode::NOT_FOUND, Json(json!({"error": "pool is not in the registry"}))).into_response(),
        Err(ReportError::Off) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "pool names are switched off"}))).into_response(),
    }
}

fn text(s: impl Into<String>) -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], s.into()).into_response()
}

fn text_error(r: Result<String, DetailError>) -> Response {
    match r {
        Ok(s) => text(s),
        Err(DetailError::Bad(m)) => (StatusCode::BAD_REQUEST, m).into_response(),
        Err(DetailError::NotFound) => (StatusCode::NOT_FOUND, "Not Found").into_response(),
        Err(DetailError::Pruned) => (StatusCode::GONE, "the node has pruned this block").into_response(),
        Err(DetailError::Node(e)) => {
            tracing::warn!("compat lookup failed: {e:#}");
            (StatusCode::BAD_GATEWAY, "the node does not answer").into_response()
        }
    }
}

/// The mempool.space compatible subset (`/api/...`), see `compat.rs`.
fn compat_routes() -> Router<Arc<Chain>> {
    use super::compat as k;
    type S = State<Arc<Chain>>;
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Router::new()
        .route("/api/v1/fees/recommended", get(|State(c): S| async move { Json(k::fees(&fees_view(&c.snapshot().c))) }))
        .route("/api/v1/fees/mempool-blocks", get(|State(c): S| async move { Json(k::mempool_blocks(&projected_view(&c.snapshot().c))) }))
        .route("/api/v1/difficulty-adjustment", get(move |State(c): S| async move { Json(k::difficulty_adjustment(&difficulty_view(&c.snapshot().c), now())) }))
        .route("/api/mempool", get(|State(c): S| async move { Json(k::mempool(&mempool_view(&c.snapshot().c))) }))
        .route("/api/blocks/tip/height", get(|State(c): S| async move { text(c.snapshot().c.tip.height.to_string()) }))
        .route("/api/blocks/tip/hash", get(|State(c): S| async move { text(c.snapshot().c.tip.hash.clone()) }))
        .route("/api/block-height/:h", get(|State(c): S, Path(h): Path<u32>| async move {
            text_error(c.block(&h.to_string()).await.map(|b| b["hash"].as_str().unwrap_or("").to_string()))
        }))
        .route("/api/block/:hash", get(|State(c): S, Path(id): Path<String>| async move { reply(c.block(&id).await.map(|b| k::block(&b))) }))
        .route("/api/block/:hash/status", get(|State(c): S, Path(id): Path<String>| async move { reply(c.block(&id).await.map(|b| k::block_status(&b))) }))
        .route("/api/v1/blocks", get(|State(c): S| async move { compat_blocks(&c, None).await }))
        .route("/api/v1/blocks/:height", get(|State(c): S, Path(h): Path<u32>| async move { compat_blocks(&c, Some(h)).await }))
        .route("/api/blocks", get(|State(c): S| async move { compat_blocks(&c, None).await }))
        .route("/api/blocks/:height", get(|State(c): S, Path(h): Path<u32>| async move { compat_blocks(&c, Some(h)).await }))
        .route("/api/tx/:txid", get(|State(c): S, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            reply(c.tx(&id, q.get("block").map(String::as_str)).await.map(|t| if t["replaced"].is_object() { Value::Null } else { k::tx(&t) }).and_then(|v| if v.is_null() { Err(DetailError::NotFound) } else { Ok(v) }))
        }))
        .route("/api/tx/:txid/status", get(|State(c): S, Path(id): Path<String>| async move { reply(c.tx(&id, None).await.map(|t| k::tx_status(&t))) }))
        .route("/api/tx/:txid/hex", get(|State(c): S, Path(id): Path<String>| async move {
            text_error(c.tx(&id, None).await.and_then(|t| t["hex"].as_str().map(String::from).ok_or(DetailError::NotFound)))
        }))
        .route("/api/tx", post(compat_broadcast))
        .route("/api/address/:addr", get(|State(c): S, Path(a): Path<String>| async move { reply(c.address(&a).await.map(|v| k::address(&v))) }))
        .route("/api/address/:addr/txs", get(|State(c): S, Path(a): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            reply(c.compat_address_txs(&a, q.get("after_txid").map(String::as_str)).await)
        }))
}

/// The ten blocks up to `from` (default: the tip), newest first.
async fn compat_blocks(c: &Chain, from: Option<u32>) -> Response {
    let tip = c.snapshot().c.tip.height;
    let list = c.blocks_from(from.unwrap_or(tip)).await;
    let mut out: Vec<Value> = Vec::new();
    for b in list.iter().take(10) {
        out.push(super::compat::block(&block_json(c, b)));
    }
    Json(Value::Array(out)).into_response()
}

/// `POST /api/tx`: the raw hex as body, the answer is the txid as text (mempool.space behaviour).
async fn compat_broadcast(State(c): State<Arc<Chain>>, body: axum::body::Bytes) -> Response {
    use super::detail::BroadcastError;
    if body.len() > super::detail::BROADCAST_MAX + 64 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "transaction too large").into_response();
    }
    match c.broadcast(std::str::from_utf8(&body).unwrap_or("").trim()).await {
        Ok(txid) => text(txid),
        Err(BroadcastError::Off) => (StatusCode::SERVICE_UNAVAILABLE, "broadcasting is switched off on this instance").into_response(),
        Err(BroadcastError::Bad(m)) => (StatusCode::BAD_REQUEST, m).into_response(),
        Err(BroadcastError::Rejected { code, message }) => (StatusCode::BAD_REQUEST, format!("sendrawtransaction RPC error {code}: {message}")).into_response(),
        Err(BroadcastError::Node(e)) => {
            tracing::warn!("broadcast failed: {e:#}");
            (StatusCode::BAD_GATEWAY, "the node does not answer").into_response()
        }
    }
}

/// A signed transaction as hex (plain body or `{"hex": ...}`) goes to the node; a refusal by the node is a 400 with its reason.
async fn broadcast(State(c): State<Arc<Chain>>, body: axum::body::Bytes) -> Response {
    use super::detail::BroadcastError;
    if body.len() > super::detail::BROADCAST_MAX + 64 {
        return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"error": "transaction too large"}))).into_response();
    }
    let text = std::str::from_utf8(&body).unwrap_or("");
    let hex = match serde_json::from_str::<Value>(text) {
        Ok(v) => v["hex"].as_str().unwrap_or("").to_string(),
        Err(_) => text.to_string(),
    };
    match c.broadcast(hex.trim()).await {
        Ok(txid) => Json(json!({"txid": txid})).into_response(),
        Err(BroadcastError::Off) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "broadcasting is switched off on this instance"}))).into_response(),
        Err(BroadcastError::Bad(m)) => (StatusCode::BAD_REQUEST, Json(json!({"error": m}))).into_response(),
        Err(BroadcastError::Rejected { code, message }) => (StatusCode::BAD_REQUEST, Json(json!({"error": message, "code": code}))).into_response(),
        Err(BroadcastError::Node(e)) => {
            tracing::warn!("broadcast failed: {e:#}");
            (StatusCode::BAD_GATEWAY, Json(json!({"error": "the node does not answer"}))).into_response()
        }
    }
}

/// The transactions of projected block `n` as `[txid, weight, fee]`, highest fee rate first.
fn cells_view(s: &Content, n: usize) -> Response {
    match s.mempool.projected.get(n) {
        Some(b) => Json(json!({"n": n, "nTx": b.n_tx, "weight": b.weight, "maxWeight": super::model::BLOCK_WEIGHT, "medianFee": b.median, "feeRange": [b.low, b.high],
            "cells": b.cells.iter().map(|c| json!([c.id, c.weight, c.fee])).collect::<Vec<_>>()})).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response(),
    }
}

fn difficulty_view(s: &Content) -> Value {
    use super::blocks::{issued, max_supply, subsidy, BLOCK_SPACING, EPOCH_BLOCKS, HALVING_INTERVAL};
    let e = &s.epoch;
    let h = s.tip.height;
    let next_halving = (h / HALVING_INTERVAL + 1) * HALVING_INTERVAL;
    let schedule: Vec<Value> = (1..=6u32)
        .map(|k| {
            let at = (h / HALVING_INTERVAL + k) * HALVING_INTERVAL;
            json!({"era": at / HALVING_INTERVAL, "height": at, "subsidy": subsidy(at), "estTime": s.tip.time + (at - h) as u64 * BLOCK_SPACING})
        })
        .collect();
    let pace = (e.blocks_in > 0 && s.tip.time > e.start_time).then(|| (s.tip.time - e.start_time) as f64 / e.blocks_in as f64);
    json!({
        "difficulty": s.difficulty,
        "epoch": {"startHeight": e.start_height, "startTime": e.start_time, "blocksIn": e.blocks_in, "blocksTotal": EPOCH_BLOCKS, "progress": e.blocks_in as f64 / EPOCH_BLOCKS as f64,
                  "changePct": e.change_pct, "estTime": e.est_time, "remainingBlocks": EPOCH_BLOCKS - e.blocks_in, "blockTime": pace, "targetBlockTime": BLOCK_SPACING},
        "halving": {"subsidy": subsidy(h), "nextSubsidy": subsidy(next_halving), "nextHeight": next_halving, "remainingBlocks": next_halving - h,
                    "estTime": s.tip.time + (next_halving - h) as u64 * BLOCK_SPACING, "era": h / HALVING_INTERVAL, "interval": HALVING_INTERVAL,
                    "issued": issued(h), "maxSupply": max_supply(), "schedule": schedule},
    })
}

fn fees_view(s: &Content) -> Value {
    let f = &s.fees;
    json!({"fastestFee": f.fastest, "halfHourFee": f.half_hour, "hourFee": f.hour, "economyFee": f.economy, "minimumFee": f.minimum, "estimated": f.estimated})
}

fn snapshot_event(c: &Chain, s: &Snapshot) -> Value {
    json!({"seq": s.seq, "info": info_view(c, &s.c), "mempool": mempool_view(&s.c), "fees": fees_view(&s.c),
           "projected": projected_view(&s.c), "blocks": recent_view(c, &s.c), "difficulty": difficulty_view(&s.c)})
}

/// Counts an open event stream and gives the slot back when the stream is dropped.
struct StreamSlot(Arc<Chain>);
impl Drop for StreamSlot {
    fn drop(&mut self) {
        self.0.streams.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn events(State(c): State<Arc<Chain>>) -> Response {
    if c.streams.fetch_add(1, Ordering::Relaxed) >= MAX_STREAMS {
        c.streams.fetch_sub(1, Ordering::Relaxed);
        return (StatusCode::SERVICE_UNAVAILABLE, "too many open streams").into_response();
    }
    let slot = StreamSlot(c.clone());
    let stream = WatchStream::new(c.subscribe()).map(move |s| {
        Ok::<_, Infallible>(Event::default().event("snapshot").json_data(snapshot_event(&slot.0, &s)).unwrap_or_else(|_| Event::default().comment("encode error")))
    });
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> = Box::pin(stream);
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))).into_response()
}

#[derive(Clone)]
struct Gate {
    limiter: Arc<Limiter>,
    trust_proxy: bool,
}

async fn guard(State(g): State<Gate>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next) -> Response {
    let ip = client_ip(peer.ip(), req.headers(), g.trust_proxy);
    let limited = crate::public::rate_limited(req.uri().path());
    let mut resp = if !limited || g.limiter.allow(ip) {
        next.run(req).await
    } else {
        let mut r = (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
        r
    };
    harden(&mut resp);
    resp
}

/// Service mode "mempool": the explorer alone on the public listener, no pool, no wallet, no operator listener.
pub async fn serve_standalone(cfg: Config, chain: Arc<Chain>) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(&cfg.public.listen).await?;
    tracing::info!("photond {} (mempool mode) listening on {}", crate::version::release(), cfg.public.listen);
    tokio::spawn(chain.clone().run());
    tokio::spawn(chain.clone().index_run());
    tokio::spawn(chain.clone().pools_run());
    tokio::spawn(chain.clone().fiat_run());
    tokio::spawn(chain.clone().pending_run());
    let music = crate::music::dir(&cfg.api.music_dir, &cfg.api.ui_dir);
    let playlist = music.clone();
    let gate = Gate { limiter: Arc::new(Limiter::new(cfg.public.rate_per_min)), trust_proxy: cfg.public.trust_proxy };
    let app = routes(chain)
        .merge(crate::public::assets(&cfg.api.ui_dir, &["/", "/block/*id", "/tx/*txid", "/blocks", "/mempool-block/*n", "/address/*addr", "/mining", "/graphs", "/rbf", "/difficulty", "/broadcast"]))
        .route("/music/playlist.json", get(move || crate::music::playlist_response(playlist.clone())))
        .nest_service("/music", crate::music::files(music))
        .layer(middleware::from_fn_with_state(gate, guard));
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
