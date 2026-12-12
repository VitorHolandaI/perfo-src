# examples/

Ferramentas de medição que não fazem parte do produto. Existem para as
afirmações sobre memória neste repositório serem medidas e não estimadas —
várias delas já se mostraram erradas por um fator grande quando finalmente
foram medidas.

Não entram no `bundle.json` nem em nada que o marketplace publica: `cargo`
compila `examples/` só sob `cargo run --example` e `cargo test`.

## `replay_cost.rs`

Mede o pico de RSS do caminho de replay do TUI, o
`recordings::load_recording_payload` que `src/tui/history/session.rs` usa para
carregar uma gravação salva.

```bash
cargo run --release --example replay_cost -- rec-20261211-200648
```

Medido com ele: uma gravação de 485 MB (40.000 amostras) custa **4,55 GB** de
pico, ou 9,4x o tamanho do arquivo, porque o arquivo vira `Value` inteiro antes
de virar `Vec<HistorySample>`. É o problema que o `spool.rs` resolveu do lado
da escrita, ainda de pé do lado da leitura.
