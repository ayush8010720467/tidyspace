//! cargo run --release -p tidyspace-core --example devices
use tidyspace_core::devices::DeviceKind;
fn main() {
    let p = tidyspace_core::current();
    for k in DeviceKind::ALL {
        let t = std::time::Instant::now();
        let d = p.devices(k).unwrap_or_default();
        println!("{:?} ({} in {:?})", k, d.len(), t.elapsed());
        for x in d {
            println!("   {}{}  [{}]  {}", x.name, if x.built_in { " (built-in)" } else { "" }, x.details, x.key);
        }
    }
}
