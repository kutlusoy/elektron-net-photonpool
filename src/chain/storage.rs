use super::Chain;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Serialized header size and the largest block the consensus weight limit allows.
const HEADER_BYTES: u64 = 80;
const MAX_BLOCK_BYTES: u64 = 4_000_000;
const REFRESH: Duration = Duration::from_secs(600);
const UTXO_INFO_TIMEOUT: Duration = Duration::from_secs(180);

/// Size of a file or of everything below a directory; unreadable entries count as zero.
fn tree_size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if m.is_file() {
        return m.len();
    }
    if !m.is_dir() {
        return 0;
    }
    std::fs::read_dir(p).map(|d| d.flatten().map(|e| tree_size(&e.path())).sum()).unwrap_or(0)
}

/// What the node data directory holds, by kind. Returns None when the directory cannot be read.
fn scan_datadir(dir: &str) -> Option<Value> {
    let root = Path::new(dir);
    std::fs::read_dir(root).ok()?;
    let (mut blocks, mut undo, mut other) = (0u64, 0u64, 0u64);
    if let Ok(d) = std::fs::read_dir(root.join("blocks")) {
        for e in d.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let s = tree_size(&e.path());
            if n.starts_with("blk") {
                blocks += s;
            } else if n.starts_with("rev") {
                undo += s;
            } else if n != "index" {
                other += s;
            }
        }
    }
    let block_index = tree_size(&root.join("blocks").join("index"));
    let chainstate = tree_size(&root.join("chainstate"));
    let indexes = tree_size(&root.join("indexes"));
    let mut snapshots = Vec::new();
    if let Ok(d) = std::fs::read_dir(root.join("snapshots")) {
        for e in d.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(h) = n.split('-').next().and_then(|h| h.parse::<u32>().ok()) {
                if n.ends_with(".dat") {
                    snapshots.push(json!({"height": h, "file": n, "size": tree_size(&e.path())}));
                }
            }
        }
    }
    let snapshot_bytes: u64 = tree_size(&root.join("snapshots"));
    let mut rest = 0u64;
    if let Ok(d) = std::fs::read_dir(root) {
        for e in d.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !["blocks", "chainstate", "indexes", "snapshots"].contains(&n.as_str()) {
                rest += tree_size(&e.path());
            }
        }
    }
    Some(json!({"blocks": blocks, "undo": undo, "blockIndex": block_index, "chainstate": chainstate, "indexes": indexes, "snapshots": snapshot_bytes,
                "snapshotFiles": snapshots, "other": other + rest, "total": blocks + undo + block_index + chainstate + indexes + snapshot_bytes + other + rest}))
}

impl Chain {
    /// Sizes of what the node keeps on disk, refreshed every ten minutes (the UTXO set statistics are too heavy for every request).
    pub async fn storage_run(self: Arc<Self>) {
        loop {
            let v = self.storage_collect().await;
            *self.storage.lock().unwrap() = Some(Arc::new(v));
            tokio::time::sleep(REFRESH).await;
        }
    }

    async fn storage_collect(&self) -> Value {
        let info = self.node.call("getblockchaininfo", json!([])).await.ok();
        let utxo = tokio::time::timeout(UTXO_INFO_TIMEOUT, self.node.call("gettxoutsetinfo", json!(["none"]))).await.ok().and_then(Result::ok);
        let dir = self.cfg.node_datadir.clone();
        let fs = if dir.is_empty() { None } else { tokio::task::spawn_blocking(move || scan_datadir(&dir)).await.ok().flatten() };
        let db = self.cfg.db_path.clone();
        let explorer_db = if db.is_empty() { 0 } else { tokio::task::spawn_blocking(move || ["", "-wal", "-shm"].iter().map(|x| tree_size(Path::new(&format!("{db}{x}")))).sum::<u64>()).await.unwrap_or(0) };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        json!({
            "updated": now,
            "node": {"sizeOnDisk": info.as_ref().map(|i| i["size_on_disk"].clone()), "pruned": info.as_ref().map(|i| i["pruned"].clone()),
                     "blocks": info.as_ref().map(|i| i["blocks"].clone()), "headers": info.as_ref().map(|i| i["headers"].clone())},
            "utxo": utxo.map(|u| json!({"txouts": u["txouts"], "transactions": u["transactions"], "diskSize": u["disk_size"], "bogosize": u["bogosize"], "height": u["height"]})),
            "files": fs,
            "explorerDb": explorer_db,
        })
    }

    pub fn storage_view(&self) -> Value {
        let c = self.snapshot().c.clone();
        let interval = super::prune_depth(&self.network);
        let h = c.tip.height;
        let last = h / interval * interval;
        let next = last + interval;
        let kept = (h as u64 + 1).min(interval as u64);
        let stored = self.storage.lock().unwrap().clone();
        let size = stored.as_ref().and_then(|s| s["files"]["snapshotFiles"].as_array().and_then(|f| f.iter().find(|x| x["height"] == last).cloned())).and_then(|f| f["size"].as_u64());
        json!({
            "snapshot": {"interval": interval, "height": h, "lastCheckpoint": last, "nextCheckpoint": next, "remainingBlocks": next - h,
                         "estTime": c.tip.time + (next - h) as u64 * super::blocks::BLOCK_SPACING, "size": size},
            "limits": {"headers": (h as u64 + 1) * HEADER_BYTES, "blocks": kept * MAX_BLOCK_BYTES, "undo": kept * MAX_BLOCK_BYTES, "keptBlocks": kept},
            "storage": stored.map(|s| (*s).clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_groups_by_kind() {
        let d = std::env::temp_dir().join(format!("photon-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("blocks")).unwrap();
        std::fs::create_dir_all(d.join("chainstate")).unwrap();
        std::fs::create_dir_all(d.join("snapshots")).unwrap();
        std::fs::write(d.join("blocks/blk00000.dat"), vec![0u8; 100]).unwrap();
        std::fs::write(d.join("blocks/rev00000.dat"), vec![0u8; 40]).unwrap();
        std::fs::write(d.join("chainstate/000001.ldb"), vec![0u8; 25]).unwrap();
        std::fs::write(d.join("snapshots/197280-abcd.dat"), vec![0u8; 7]).unwrap();
        std::fs::write(d.join("debug.log"), vec![0u8; 3]).unwrap();
        let v = scan_datadir(d.to_str().unwrap()).unwrap();
        assert_eq!((v["blocks"].as_u64(), v["undo"].as_u64(), v["chainstate"].as_u64()), (Some(100), Some(40), Some(25)));
        assert_eq!(v["snapshots"].as_u64(), Some(7));
        assert_eq!(v["snapshotFiles"][0]["height"].as_u64(), Some(197280));
        assert_eq!(v["total"].as_u64(), Some(175));
        assert!(scan_datadir("/nonexistent-photon-dir").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
