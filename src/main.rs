mod accounting;
mod addr;
mod api;
mod chain;
mod config;
mod devices;
mod diff;
mod ledger;
mod music;
mod photon;
mod pool;
mod public;
mod registry;
mod rpc;
mod stratum;
mod template;
mod tx;
mod version;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use pool::{Pool, ShareResult, Submission, POOL_VERSION_SHIFT};
use serde_json::json;
use std::path::PathBuf;
use template::{grind, header_hash};

#[derive(Parser)]
#[command(name = "photond", version, about = "Headless mining pool daemon for Elektron Net")]
struct Cli {
    #[arg(short, long, default_value = "photond.toml")]
    config: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon: follow the node, build candidates, serve the admin API and UI.
    Run,
    /// Build and fully validate all candidates once; with --mine also solve and submit one block (regtest).
    Check {
        #[arg(long)]
        mine: bool,
    },
    /// Photon gateway (miner side, next to its own patched node); config from --gateway-config.
    Gateway {
        #[arg(long)]
        gateway_config: PathBuf,
    },
    /// Photon: simulate many gateways against a pool (load test); config from --load-config.
    PhotonLoad {
        #[arg(long)]
        load_config: PathBuf,
    },
    /// Photon: derive a payout plan and the node candidate from JSON on stdin (cross-language tests).
    PhotonPlan,
    /// Photon: check a coinbase against a plan, JSON on stdin (cross-language tests).
    PhotonCheck,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let cli = Cli::parse();
    if matches!(cli.cmd, Cmd::PhotonPlan | Cmd::PhotonCheck) {
        let input: serde_json::Value = serde_json::from_reader(std::io::stdin())?;
        let out = if matches!(cli.cmd, Cmd::PhotonPlan) { photon::cli::run_plan(&input) } else { photon::cli::run_check(&input) };
        match out {
            Ok(v) => println!("{v}"),
            Err(e) => {
                println!("{}", json!({"ok": false, "error": format!("{e:#}")}));
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    match cli.cmd {
        Cmd::Run => loop {
            let cfg = config::Config::load(&cli.config)?;
            let attempt = if cfg.runs_pool() {
                Pool::connect(cfg).await.map(Started::Pool)
            } else {
                chain::Chain::connect(&cfg).await.map(|c| Started::Explorer(cfg, c))
            };
            match attempt {
                Ok(Started::Pool(pool)) => return run(pool).await,
                Ok(Started::Explorer(cfg, chain)) => return chain::web::serve_standalone(cfg, chain).await,
                Err(e) => {
                    tracing::warn!("waiting for the node: {e:#}");
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                }
            }
        },
        Cmd::Gateway { gateway_config } => photon::gateway::run(toml::from_str(&std::fs::read_to_string(&gateway_config)?)?).await,
        Cmd::PhotonLoad { load_config } => photon::loadgen::run(toml::from_str(&std::fs::read_to_string(&load_config)?)?).await,
        Cmd::PhotonPlan | Cmd::PhotonCheck => unreachable!(),
        Cmd::Check { mine } => {
            let cfg = config::Config::load(&cli.config)?;
            if !cfg.runs_pool() {
                bail!("check needs the pool: service.mode is \"mempool\"");
            }
            check(Pool::connect(cfg).await?, mine).await
        }
    }
}

enum Started {
    Pool(std::sync::Arc<Pool>),
    Explorer(config::Config, std::sync::Arc<chain::Chain>),
}

async fn run(pool: std::sync::Arc<Pool>) -> Result<()> {
    let chain = if pool.cfg.explorer_on() {
        let c = chain::Chain::connect(&pool.cfg).await?;
        tokio::spawn(c.clone().run());
        tokio::spawn(c.clone().index_run());
        tokio::spawn(c.clone().pools_run());
        tokio::spawn(c.clone().fiat_run());
        tokio::spawn(c.clone().pending_run());
        tokio::spawn(c.clone().storage_run());
        pool.event("info", "explorer module running".into());
        let (p, c2) = (pool.clone(), c.clone());
        tokio::spawn(async move {
            let name = if p.cfg.registry.name.trim().is_empty() { p.cfg.public.name.trim().to_string() } else { p.cfg.registry.name.trim().to_string() };
            if name.is_empty() {
                return;
            }
            loop {
                if let Ok(rows) = p.ledger.call(|c| ledger::recent_blocks(c, 2000)).await {
                    c2.name_own_blocks(&name, rows.into_iter().map(|r| r.hash));
                }
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
        });
        Some(c)
    } else {
        None
    };
    let listener = tokio::net::TcpListener::bind(&pool.cfg.api.listen).await?;
    pool.event("info", format!("photond {} listening on {}", version::release(), pool.cfg.api.listen));
    tokio::spawn(pool.registry.clone().run(pool.clone()));
    tokio::spawn(pool.clone().run_tip_loop());
    tokio::spawn(pool.clone().run_accounting());
    if pool.cfg.public.enabled {
        let p = pool.clone();
        let public_chain = chain.clone();
        tokio::spawn(async move {
            if let Err(e) = public::serve(p.clone(), public_chain).await {
                p.event("err", format!("public page stopped: {e}"));
            }
        });
    }
    if pool.cfg.stratum.enabled {
        tokio::spawn(stratum::serve(pool.clone()));
    }
    if pool.cfg.photon.enabled {
        let svc = photon::service::PhotonService::new(pool.clone())?;
        let _ = pool.photon.set(svc.clone());
        tokio::spawn(async move {
            if let Err(e) = svc.clone().run().await {
                svc.pool.event("err", format!("photon listener stopped: {e:#}"));
            }
        });
    }
    let photon = pool.photon.get().cloned();
    let flush_pool = pool.clone();
    axum::serve(listener, api::router(pool, chain)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    if let Err(e) = flush_pool.flush_shares().await {
        tracing::warn!("could not write the share aggregates on shutdown: {e:#}");
    }
    if let Some(ph) = photon {
        ph.flush_trust().await;
    }
    Ok(())
}

async fn check(pool: std::sync::Arc<Pool>, mine: bool) -> Result<()> {
    let epoch = pool.build_epoch(usize::MAX).await?;
    let mut report = json!({
        "height": epoch.height, "tip": epoch.tip_hex, "candidates": epoch.candidates.len(),
        "configured": pool.payouts.len(), "rejected": pool.stats.candidates_rejected.load(std::sync::atomic::Ordering::Relaxed),
        "fetch_ms": pool.stats.last_fetch_ms.load(std::sync::atomic::Ordering::Relaxed),
    });
    if epoch.candidates.len() != pool.active_candidates.load(std::sync::atomic::Ordering::Relaxed).min(pool.payouts.len()) {
        println!("{report}");
        bail!("some candidates were rejected by the node");
    }
    if mine {
        let (_, unit) = epoch.next_unit();
        let c = &epoch.candidates[unit.cand];
        let version = c.version | ((unit.slice as u32) << POOL_VERSION_SHIFT);
        let ntime = c.curtime.max(c.mintime) + unit.ntime_off;
        let Some(nonce) = grind(c, version, ntime, &c.target) else { bail!("no nonce found") };
        let verdict = epoch.check_share(&Submission { cand: unit.cand, slice: unit.slice, ntime, version, nonce }, &c.target);
        if verdict != ShareResult::Block {
            bail!("own share check disagrees: {verdict:?}");
        }
        let mut hash = header_hash(&c.header(version, ntime, nonce));
        hash.reverse();
        let result = pool.node.submit_block(&c.block_hex(version, ntime, nonce)).await?;
        let best = pool.node.best_block_hash().await?;
        report["mined"] = json!({"hash": hex::encode(hash), "submitblock": result, "accepted": result.is_none() && best == hex::encode(hash)});
        println!("{report}");
        if report["mined"]["accepted"] != true {
            bail!("node did not accept the mined block");
        }
        return Ok(());
    }
    println!("{report}");
    Ok(())
}
