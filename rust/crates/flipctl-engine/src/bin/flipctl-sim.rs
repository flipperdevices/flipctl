//! Prints a simulated radio scenario as JSON lines: `flipctl-sim weather`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
    let Some(mut sim) = flipctl_engine::sim::Sim::new(&args, seed) else {
        eprintln!("usage: flipctl-sim <{}> [--freq MHZ] [--host HOST]", flipctl_engine::sim::SCENARIOS.join("|"));
        std::process::exit(2);
    };
    let dt = std::time::Duration::from_millis(sim.interval_ms() as u64);
    while let Some(lines) = sim.step() {
        for l in lines {
            println!("{l}");
        }
        std::thread::sleep(dt);
    }
}
