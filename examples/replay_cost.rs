//! Mede o custo de memoria do caminho de replay do TUI.
//!
//! Nao faz parte do produto: existe para a afirmacao sobre RAM no replay ser
//! medida e nao estimada. Uso: cargo run --release --example replay_cost -- <id>

// qual:allow(test_quality, untested) reason: "ferramenta de medicao fora do produto; le /proc/self/status e nao tem o que afirmar"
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
    let modo = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "novo".to_string());
    println!("pico antes de carregar: {} kB", peak_rss_kb());

    let path = perfo::recordings::recording_path_for_target(&id).expect("caminho");

    if modo == "antigo" {
        // O caminho que o replay usava ate a v0.1.9, reproduzido aqui porque a
        // funcao que o fazia (`load_recording_payload`) saiu do codigo quando
        // deixou de ter chamador. Sem isto a regressao nao teria com o que ser
        // comparada.
        let reader = std::io::BufReader::new(std::fs::File::open(&path).expect("abre"));
        let mut payload: serde_json::Value =
            serde_json::from_reader(reader).expect("gravacao inteira");
        println!("pico apos carregar o arquivo inteiro: {} kB", peak_rss_kb());
        let typed: Vec<serde_json::Value> =
            serde_json::from_value(payload["samples"].take()).expect("converte");
        println!("pico apos a segunda conversao: {} kB", peak_rss_kb());
        println!("amostras: {}", typed.len());
        return;
    }

    // O caminho novo: serie reduzida, e uma janela de processos por vez.
    let doc = perfo::recordings::timeline_series(&id).expect("serie reduzida");
    let n = doc["samples"].as_array().map(|a| a.len()).unwrap_or(0);
    println!("pico apos a serie reduzida: {} kB", peak_rss_kb());

    for idx in [0, n / 2, n.saturating_sub(1)] {
        let (slices, total) = perfo::recordings::recording_window(&path, idx, 25).expect("janela");
        println!(
            "  janela em {idx}: {} fatias de {total}, pico {} kB",
            slices.len(),
            peak_rss_kb()
        );
    }
    println!("amostras: {n}");
}
