//! Mede o custo de memoria do caminho de replay do TUI.
//!
//! Nao faz parte do produto: existe para a afirmacao sobre RAM no replay ser
//! medida e nao estimada. Uso: cargo run --release --example replay_cost -- <id>

fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM"))
                .and_then(|l| l.split_whitespace().nth(1).map(str::to_string))
        })
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn main() {
    let id = std::env::args().nth(1).expect("passe o id da gravacao");
    println!("pico antes de carregar: {} kB", peak_rss_kb());
    let payload = perfo::recordings::load_recording_payload(&id).expect("carrega");
    println!("pico apos load_recording_payload: {} kB", peak_rss_kb());
    let n = payload.samples.as_array().map(|a| a.len()).unwrap_or(0);
    let samples: serde_json::Value = payload.samples;
    let typed: Vec<serde_json::Value> = serde_json::from_value(samples).expect("converte");
    println!("pico apos a segunda conversao: {} kB", peak_rss_kb());
    println!("amostras: {} / {}", typed.len(), n);
}
