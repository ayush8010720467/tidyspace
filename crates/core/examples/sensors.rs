//! cargo run --release -p tidyspace-core --example sensors   (prints every 2 s for 10 s)
fn main() {
    let p = tidyspace_core::current();
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let r = p.sensors();
        println!("{:?} in {:?}", r, t.elapsed());
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
