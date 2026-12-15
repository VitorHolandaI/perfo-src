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

Dois modos: `antigo` reproduz o caminho que o replay usava até a v0.1.9, e
`novo` mede o atual.

```bash
cargo run --release --example replay_cost -- rec-20261215-162511 antigo
cargo run --release --example replay_cost -- rec-20261215-162511 novo
```

O modo `antigo` carrega o arquivo inteiro aqui dentro em vez de chamar código
do produto: a função que fazia isso (`load_recording_payload`) saiu quando
deixou de ter chamador, e sem reproduzi-la a regressão não teria com o que ser
comparada.

Medido numa gravação de 425 MB com 40.000 amostras:

| caminho | pico de RSS |
| --- | --- |
| arquivo inteiro (antigo) | 3,65 GB |
| série reduzida, primeira carga | 244 MB |
| série reduzida, com sidecar | **137 MB** |

O pico do caminho novo não muda conforme se navega: medido nos índices 0,
20.000 e 39.999, ficou igual nos três.
