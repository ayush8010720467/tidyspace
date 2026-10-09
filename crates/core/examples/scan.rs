//! Benchmark: scan the default roots into a database and print timings.
//! cargo run --release -p tidyspace-core --example scan -- /path/to/index.db

use std::sync::atomic::AtomicBool;
use std::time::Instant;
use tidyspace_core::{scanner, Classifier, Index, Progress, ScanOptions};

fn main() {
    let db = std::env::args().nth(1).expect("usage: scan <db-path>");
    let home = scanner::home_dir();
    let opts = ScanOptions { roots: scanner::default_roots(&home), file_record_min: 1 << 20 };
    let volume = tidyspace_core::current().volume_info(&home).ok();
    let mut idx = Index::open(db.as_ref()).unwrap();

    let t = Instant::now();
    let s = idx
        .scan(&opts, &Classifier::new(&home), volume, &Progress::default(), &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    println!("scan: {:.1}s  files={} dirs={} denied={} bytes={:.1} GB",
        t.elapsed().as_secs_f64(), s.files, s.dirs, s.denied, s.total_bytes as f64 / 1e9);
    for c in &s.categories {
        println!("  {:?}: {:.2} GB", c.category, c.bytes as f64 / 1e9);
    }
    if let Some(v) = volume {
        println!("volume: total={:.1} GB used={:.1} GB available={:.1} GB purgeable={:.1} GB",
            v.total as f64 / 1e9, v.used as f64 / 1e9, v.available as f64 / 1e9, v.purgeable as f64 / 1e9);
    }
    let t = Instant::now();
    let groups = idx.cleanup_candidates(&tidyspace_core::rules::builtin(), &home).unwrap();
    println!("cleanup candidates in {:?}:", t.elapsed());
    for g in &groups {
        println!("  {:>8.2} GB  {:?}  {} ({} items)", g.bytes as f64 / 1e9, g.rule.risk, g.rule.name, g.item_count);
    }
    let t = Instant::now();
    let suggestions = idx
        .suggestions(&tidyspace_core::rules::builtin(), &home, tidyspace_core::current(), Default::default())
        .unwrap();
    println!("suggestions in {:?}:", t.elapsed());
    for g in &suggestions {
        println!("  {:>8.2} GB  {:?}  {} ({} items)", g.bytes as f64 / 1e9, g.rule.risk, g.rule.name, g.item_count);
        for c in g.items.iter().take(3) {
            println!("      {:>8.2} GB  {}", c.bytes as f64 / 1e9, c.path.replace(home.to_str().unwrap(), "~"));
        }
    }
    for run in ["cold", "cached"] {
        let t = Instant::now();
        let progress = tidyspace_core::DupeProgress::default();
        let r = idx
            .find_duplicates(&home, tidyspace_core::current(), 1 << 20, &progress, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        println!(
            "duplicates ({run}): {} groups, {:.2} GB reclaimable, {} files compared, {:.2} GB read, in {:?}",
            r.groups.len(), r.reclaimable as f64 / 1e9, r.files_compared, r.bytes_read as f64 / 1e9, t.elapsed()
        );
        if run == "cached" {
            for g in r.groups.iter().take(5) {
                println!("  {:>7.2} GB reclaimable, {} copies:", g.reclaimable as f64 / 1e9, g.files.len());
                for f in &g.files {
                    println!("      {} {}", if f.keep { "keep" } else { "    " }, f.path.replace(home.to_str().unwrap(), "~"));
                }
            }
        }
    }
    let t = Instant::now();
    let opened = tidyspace_core::current().last_opened(&opts.roots);
    println!("spotlight: {} opened items in {:?}", opened.len(), t.elapsed());

    let t = Instant::now();
    let top = idx.children(None, 60).unwrap();
    let first = idx.children(top.children[0].id, 60).unwrap();
    println!("listing: {} children in {:?}", first.children.len(), t.elapsed());
}
