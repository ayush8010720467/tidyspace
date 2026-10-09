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
    let top = idx.children(None, 60).unwrap();
    let first = idx.children(top.children[0].id, 60).unwrap();
    println!("listing: {} children in {:?}", first.children.len(), t.elapsed());
}
