//! cargo run --release -p tidyspace-core --example hardware
fn main() {
    let t = std::time::Instant::now();
    let r = tidyspace_core::current().hardware_report();
    println!("{:#?}\nin {:?}", r, t.elapsed());
}
