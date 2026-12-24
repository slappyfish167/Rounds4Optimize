//! Time to compile + instantiate the example mod scripts (match start-up cost).
//!   cargo run --release -p ss_script --example compile_cost
use std::time::Instant;
fn main() {
    let scripts: Vec<(String, Vec<u8>)> = ["gold_rush", "neon_pack"]
        .iter()
        .map(|id| (id.to_string(), std::fs::read(format!("mods/examples/{id}/scripts/{id}.wasm")).expect("example wasm")))
        .collect();
    for k in 0..4 {
        let t0 = Instant::now();
        let host = ss_script::WasmHost::new(&scripts);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        println!(
            "run {k}: WasmHost::new for {} scripts: {ms:.1} ms (errors {:?})",
            scripts.len(),
            ss_sim::script::ScriptHost::errors(&host)
        );
    }
}
