//! In-memory mempool model and the projection of the next blocks: the transactions are ordered by ancestor package fee rate, like the node's
//! block assembler, and the packages of the descendants are re-scored after every inclusion.

use serde_json::{Map, Value};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

/// Weight a block can hold for transactions: `MAX_BLOCK_WEIGHT` minus the weight the node reserves for the coinbase.
pub const BLOCK_WEIGHT: u64 = 4_000_000 - 8_000;

/// Transactions of one projected block that are kept for the block view; a larger block keeps its heaviest ones.
pub const MAX_CELLS: usize = 3000;

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    /// Fee in leptons.
    pub fee: u64,
    pub weight: u64,
    /// Indexes of the in-mempool transactions this one spends from.
    pub parents: Vec<usize>,
}

/// One transaction of a projected block.
#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub id: String,
    pub weight: u32,
    pub fee: u64,
}

/// One projected block.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Proj {
    pub n_tx: u32,
    pub weight: u64,
    pub fees: u64,
    /// Own fee rates in leptons per virtual byte: median, and the 10th and 90th percentile.
    pub median: f64,
    pub low: f64,
    pub high: f64,
    /// The transactions, highest fee rate first (shared, so a copy of the snapshot stays cheap).
    pub cells: Arc<Vec<Cell>>,
}

/// What the projected blocks do not hold.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Rest {
    pub n_tx: u32,
    pub weight: u64,
    pub fees: u64,
}

fn rate(e: &Entry) -> f64 {
    e.fee as f64 * 4.0 / e.weight.max(1) as f64
}

/// Entries of `getrawmempool true` (txid to object with `vsize`, `weight`, `fees.base`, `depends`).
pub fn parse_entries(map: &Map<String, Value>) -> Vec<Entry> {
    let index: HashMap<&str, usize> = map.keys().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    map.iter()
        .map(|(id, e)| {
            let vsize = e["vsize"].as_u64().unwrap_or(0);
            Entry {
                id: id.clone(),
                fee: (e["fees"]["base"].as_f64().unwrap_or(0.0) * 1e8).round() as u64,
                weight: e["weight"].as_u64().unwrap_or(vsize * 4),
                parents: e["depends"].as_array().map(|d| d.iter().filter_map(|t| t.as_str().and_then(|t| index.get(t).copied())).collect()).unwrap_or_default(),
            }
        })
        .collect()
}

fn key(fee: u64, weight: u64) -> u128 {
    fee as u128 * 1_000_000 / weight.max(1) as u128
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// The first `blocks` blocks the node would build from these transactions, and what is left over.
pub fn project(entries: &[Entry], blocks: usize, max_weight: u64) -> (Vec<Proj>, Rest) {
    let n = entries.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, e) in entries.iter().enumerate() {
        for &p in &e.parents {
            children[p].push(i);
        }
    }
    let mut included = vec![false; n];
    let (mut pkg_fee, mut pkg_w) = (vec![0u64; n], vec![0u64; n]);
    let mut stamp = vec![0u32; n];
    let mut gen = 0u32;
    for i in 0..n {
        gen += 1;
        let mut stack = vec![i];
        stamp[i] = gen;
        while let Some(t) = stack.pop() {
            pkg_fee[i] += entries[t].fee;
            pkg_w[i] += entries[t].weight;
            for &p in &entries[t].parents {
                if stamp[p] != gen {
                    stamp[p] = gen;
                    stack.push(p);
                }
            }
        }
    }
    let mut heap: BinaryHeap<(u128, Reverse<usize>)> = (0..n).map(|i| (key(pkg_fee[i], pkg_w[i]), Reverse(i))).collect();
    let mut out = Vec::new();
    while out.len() < blocks && !heap.is_empty() {
        let (mut used, mut misses) = (0u64, 0u32);
        let (mut fees, mut taken): (u64, Vec<usize>) = (0, Vec::new());
        let mut deferred = Vec::new();
        while let Some((k, Reverse(i))) = heap.pop() {
            if included[i] {
                continue;
            }
            let cur = key(pkg_fee[i], pkg_w[i]);
            if cur != k {
                heap.push((cur, Reverse(i)));
                continue;
            }
            if used + pkg_w[i] > max_weight {
                deferred.push(i);
                misses += 1;
                if misses >= 1000 || max_weight - used < (max_weight / 2000).max(1) {
                    break;
                }
                continue;
            }
            // the package: not yet included ancestors first, then the transaction itself
            gen += 1;
            let mut order = Vec::new();
            let mut stack = vec![(i, false)];
            while let Some((t, done)) = stack.pop() {
                if done {
                    order.push(t);
                    continue;
                }
                if included[t] || stamp[t] == gen {
                    continue;
                }
                stamp[t] = gen;
                stack.push((t, true));
                for &p in &entries[t].parents {
                    stack.push((p, false));
                }
            }
            for t in order {
                included[t] = true;
                used += entries[t].weight;
                fees += entries[t].fee;
                taken.push(t);
                // every descendant that is still waiting loses this transaction from its package
                gen += 1;
                let mut stack = vec![t];
                stamp[t] = gen;
                while let Some(d) = stack.pop() {
                    for &c in &children[d] {
                        if stamp[c] != gen {
                            stamp[c] = gen;
                            if !included[c] {
                                pkg_fee[c] -= entries[t].fee;
                                pkg_w[c] -= entries[t].weight;
                                heap.push((key(pkg_fee[c], pkg_w[c]), Reverse(c)));
                                stack.push(c);
                            }
                        }
                    }
                }
            }
        }
        for i in deferred {
            if !included[i] {
                heap.push((key(pkg_fee[i], pkg_w[i]), Reverse(i)));
            }
        }
        if taken.is_empty() {
            break;
        }
        let mut rates: Vec<f64> = taken.iter().map(|&t| rate(&entries[t])).collect();
        rates.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut cells: Vec<Cell> = taken.iter().map(|&t| Cell { id: entries[t].id.clone(), weight: entries[t].weight.min(u32::MAX as u64) as u32, fee: entries[t].fee }).collect();
        if cells.len() > MAX_CELLS {
            cells.sort_by_key(|b| std::cmp::Reverse(b.weight));
            cells.truncate(MAX_CELLS);
        }
        cells.sort_by(|a, b| (b.fee as u128 * a.weight as u128).cmp(&(a.fee as u128 * b.weight as u128)));
        out.push(Proj { n_tx: taken.len() as u32, weight: used, fees, median: percentile(&rates, 0.5), low: percentile(&rates, 0.1), high: percentile(&rates, 0.9), cells: Arc::new(cells) });
    }
    let mut rest = Rest::default();
    for (i, e) in entries.iter().enumerate() {
        if !included[i] {
            rest.n_tx += 1;
            rest.weight += e.weight;
            rest.fees += e.fee;
        }
    }
    (out, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(fee: u64, weight: u64, parents: &[usize]) -> Entry {
        Entry { id: String::new(), fee, weight, parents: parents.to_vec() }
    }

    #[test]
    fn higher_fee_rates_come_first_and_blocks_fill_to_the_limit() {
        // 4 transactions of 400 weight each, a block holds 800: the two best rates fill block 1
        let v = vec![e(100, 400, &[]), e(400, 400, &[]), e(200, 400, &[]), e(300, 400, &[])];
        let (blocks, rest) = project(&v, 8, 800);
        assert_eq!(blocks.len(), 2);
        assert_eq!((blocks[0].n_tx, blocks[0].weight, blocks[0].fees), (2, 800, 700));
        assert_eq!((blocks[1].n_tx, blocks[1].fees), (2, 300));
        assert_eq!(rest, Rest::default());
        assert!(blocks[0].median > blocks[1].median);
    }

    #[test]
    fn a_high_fee_child_pulls_its_low_fee_parent_in() {
        // parent 0 pays 4 per weight unit-ish, child 1 pays a lot, independent 2 pays more than the parent alone
        let v = vec![e(100, 400, &[]), e(2000, 400, &[0]), e(300, 400, &[])];
        let (blocks, _) = project(&v, 2, 800);
        // package (0,1) rate 2100/800 beats 2 (300/400): block 1 holds parent and child, block 2 the independent one
        assert_eq!((blocks[0].n_tx, blocks[0].fees), (2, 2100));
        assert_eq!((blocks[1].n_tx, blocks[1].fees), (1, 300));
    }

    #[test]
    fn a_parent_is_never_placed_after_its_child() {
        let v = vec![e(10, 400, &[]), e(5000, 400, &[1 - 1]), e(5000, 400, &[1])];
        // a block holds one transaction: the packages do not fit, so the chain goes out one transaction per block, parent first
        let (blocks, _) = project(&v, 3, 400);
        assert_eq!(blocks.iter().map(|b| b.fees).collect::<Vec<_>>(), vec![10, 5000, 5000]);
        let (blocks, _) = project(&v, 3, 1200);
        assert_eq!((blocks.len(), blocks[0].n_tx), (1, 3));
    }

    #[test]
    fn descendants_are_rescored_after_an_ancestor_is_included() {
        // 1 and 2 are both children of 0. 0 is cheap, 1 pays well, 2 pays little. Together 0+1 go first, then 2 alone is a normal transaction
        let v = vec![e(50, 400, &[]), e(4000, 400, &[0]), e(60, 400, &[0]), e(900, 400, &[])];
        let (blocks, rest) = project(&v, 2, 1200);
        assert_eq!(blocks[0].n_tx, 3);
        assert_eq!(blocks[0].fees, 50 + 4000 + 900);
        assert_eq!((blocks[1].n_tx, blocks[1].fees), (1, 60));
        assert_eq!(rest, Rest::default());
    }

    #[test]
    fn what_does_not_fit_in_the_requested_blocks_is_counted_as_the_rest() {
        let v: Vec<Entry> = (0..10).map(|i| e(100 + i, 400, &[])).collect();
        let (blocks, rest) = project(&v, 2, 800);
        assert_eq!(blocks.len(), 2);
        assert_eq!((rest.n_tx, rest.weight), (6, 2400));
    }

    #[test]
    fn entries_parse_from_getrawmempool() {
        let m: Value = serde_json::json!({"a": {"vsize": 100, "weight": 400, "fees": {"base": 0.000001}, "depends": []}, "b": {"vsize": 50, "fees": {"base": 0.000002}, "depends": ["a", "gone"]}});
        let v = parse_entries(m.as_object().unwrap());
        assert_eq!((v[0].fee, v[0].weight, v[0].parents.len()), (100, 400, 0));
        assert_eq!((v[1].fee, v[1].weight, v[1].parents.clone()), (200, 200, vec![0]));
    }

    #[test]
    fn a_block_keeps_its_transactions_by_fee_rate() {
        let mut v = vec![e(100, 400, &[]), e(400, 400, &[]), e(200, 400, &[])];
        for (i, x) in v.iter_mut().enumerate() {
            x.id = format!("t{i}");
        }
        let (blocks, _) = project(&v, 1, 1200);
        let ids: Vec<&str> = blocks[0].cells.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["t1", "t2", "t0"]);
        assert_eq!(blocks[0].cells[0].weight, 400);
    }
}
