//! cargo run --release -p tidyspace-core --example devices   (first and steady-state cost per kind)
use tidyspace_core::devices::DeviceKind;
fn main() {
    let p = tidyspace_core::current();
    for k in DeviceKind::ALL {
        let t = std::time::Instant::now();
        let d = p.devices(k).unwrap_or_default();
        let first = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..5 {
            p.devices(k);
        }
        println!("{:?}: {} found, first {:?}, then {:?} each", k, d.len(), first, t.elapsed() / 5);
    }
}
