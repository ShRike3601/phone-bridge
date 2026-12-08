//! Debug helper: `cargo run --example browse` lists phone-bridge laptops visible via mDNS.
fn main() {
    let mdns = mdns_sd::ServiceDaemon::new().unwrap();
    let rx = mdns.browse(phone_bridge::SERVICE_TYPE).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while let Ok(ev) = rx.recv_deadline(end) {
        println!("{ev:?}");
    }
}
