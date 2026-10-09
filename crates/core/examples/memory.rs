//! Prints a memory snapshot: cargo run --release -p tidyspace-core --example memory
use tidyspace_core::memory::MemorySampler;

fn main() {
    let p = tidyspace_core::current();
    let own = std::process::id() as i32;
    let mut s = MemorySampler::default();
    let t = std::time::Instant::now();
    s.sample(p, own, 0);
    println!("first sample in {:?}", t.elapsed());
    std::thread::sleep(std::time::Duration::from_secs(2));
    let t = std::time::Instant::now();
    let snap = s.sample(p, own, tidyspace_core::index_now()).unwrap();
    println!("second sample in {:?}", t.elapsed());
    let gb = |b: u64| b as f64 / 1e9;
    let m = snap.system;
    println!(
        "total {:.1} GB  used {:.1} (app {:.1}, wired {:.1}, compressed {:.1})  cached {:.1}  swap {:.1}  pressure {:?}",
        gb(m.total), gb(m.used), gb(m.app), gb(m.wired), gb(m.compressed), gb(m.cached), gb(m.swap_used), m.pressure
    );
    for a in snap.apps.iter().take(15) {
        println!(
            "{:>7.2} GB {:>5.1}% cpu {:>3} procs  {:?}  {}{}",
            gb(a.memory), a.cpu, a.processes, a.kind, a.name,
            a.protected.as_ref().map(|r| format!("  [{r}]")).unwrap_or_default() + &format!("  key={}", a.key)
        );
    }
}
