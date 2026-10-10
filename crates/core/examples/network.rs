//! cargo run --release -p tidyspace-core --example network
use tidyspace_core::network::{parse_nettop_apps, RateMeter, TrafficSampler};

fn main() {
    let p = tidyspace_core::current();
    let mut sampler = TrafficSampler::default();
    let mut meter = RateMeter::default();
    meter.rate(&p.interface_counters());
    sampler.sample(p, &parse_nettop_apps(&p.nettop(false).unwrap()));
    std::thread::sleep(std::time::Duration::from_secs(5));
    let (down, up) = meter.rate(&p.interface_counters());
    println!("now: down {:.1} KB/s, up {:.1} KB/s", down / 1e3, up / 1e3);
    let t = std::time::Instant::now();
    let apps = sampler.sample(p, &parse_nettop_apps(&p.nettop(false).unwrap()));
    println!("per-app sample in {:?}", t.elapsed());
    for a in apps.iter().take(10) {
        println!("  {:>9.1} KB in {:>9.1} KB out  {}{}", a.bytes_in as f64 / 1e3, a.bytes_out as f64 / 1e3, a.name, if a.system { "  [macOS]" } else { "" });
    }
    let conns = tidyspace_core::network::parse_nettop_connections(&p.nettop(true).unwrap());
    println!("{} connections, e.g.:", conns.len());
    for (_, name, c) in conns.iter().filter(|(_, _, c)| c.state == "Established").take(5) {
        println!("  {name}: {} {} -> {}", c.protocol, c.local, c.remote);
    }
}
