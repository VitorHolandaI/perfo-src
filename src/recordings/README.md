# `src/recordings/` — the flight recorder's on-disk format

This folder owns everything about a *saved* recording: where it lives, how it
is written, how a long one is scrubbed without being loaded whole, and the
`perfo record …` subcommands that expose all of it.

It has two producers and two consumers, which is the single most important
thing to know before changing anything here:

| | produces a recording | replays one |
| --- | --- | --- |
| **TUI** | `src/tui/history/session.rs` calls `save_session_data` with `Vec<HistorySample>` | `HistoryState::load_session` via `load_recording_payload` |
| **widget** | `HistoryPage.qml` pipes JSON into `perfo record save` | `HistoryPage.qml` calls `record timeline` and `record inspect` |

The two producers do not write identical JSON. `HistorySample`
(`src/tui/history/mod.rs:136`) serialises `cpu`/`mem`/`gpu` as `f32` and the
process list as `top_procs`; the widget rounds those three to integers and
names the list `processes`. Anything in this folder that reads a recorded
sample has to accept both shapes. Reading only one of them is what made a
TUI-made recording replay as three flat lines at zero in the widget.

## Files

`mod.rs` — the module's public surface and the `dispatch` router that turns
`perfo record <subcmd>` into one of the calls below. Owns `RecordingMetadata`
(what the pickers list) and `RecordingPayload` (a whole recording in memory).
Called from the CLI layer; calls every other file here.

`paths.rs` — decides where recordings live (`$XDG_DATA_HOME/perfo/recordings`,
overridable with `PERFO_RECORDINGS_DIR`) and resolves a user-supplied id or
path to a real file, refusing anything outside the store. Every other file in
this folder asks it for the directory rather than building the path itself.

`format.rs` — the duration labels (`1h 10m`) and the local timestamp strings
that name a recording (`rec-20261025-002943`). Used by `store.rs` when saving
and by `timeline.rs` when a recording has no `duration_label`.

`store.rs` — the read/write/list/delete half. `save_session_data` is the one
entry point that writes a recording, so both producers get the same header;
`prune_recordings` keeps the store at `DEFAULT_MAX_RECORDINGS` and sweeps
orphaned `.tmp` files left by a killed write. Reads go through
`load_recording_payload`, which the TUI replay uses.

**Every write here goes through `crate::atomic_write::write_atomic`** (sibling
temp + rename). The widget reads `.timeline.json` with a blocking `FileView`
while it is being written, and `inspect` reads `.offsets.bin`; an in-place
write lets a reader see half a file, and a kill mid-write leaves a truncated
file that mtime will consider fresh forever. A recording and its two sidecars
are all in this category.

`timeline.rs` — **reduce.** `record timeline` turns every sample into the
handful of scalar series the chart draws, caching the result in a
`.timeline.json` sidecar. Owns `TIMELINE_SCHEMA`: a sidecar from an older
reducer is rebuilt even though it is newer than its source, because the broken
one always is. `HistoryPage.qml` reads the sidecar directly and checks the same
number in its `timelineSchema` property, so **bump both together**.

`offsets.rs` — byte offsets per sample, used by `record inspect` to seek instead
of reading the recording. **The sidecar is validated, not just mtime-checked**:
inverted windows, non-monotonic entries, an entry past EOF or a count that
disagrees with the header's `sample_count` all force a rescan. Truncated writes
are otherwise invisible, because a derived file is always newer than its source.

Exports `process_list` and `sidecar_is_current` to `offsets.rs`, which needs
the same sample-shape rule and the same freshness rule.

The thermal series are the exception to this file's "never a null" rule. Every
other series defaults a missing value to 0, which draws as a gap; zero degrees
is instead a real cold measurement, so `temp_field` and `per_core_temps` keep
`null`. Inventing a cold machine out of an absent sensor is not a gap, it is a
wrong reading, and Intel GPUs report no temperature at all.

`offsets.rs` — **index.** `record inspect` returns the process table around one
sample. `load_offsets` scans the byte offset of each sample once into a
`.offsets.bin` sidecar of fixed 16-byte `(u64 start, u64 end)` pairs, so
scrubbing seeks with `lseek` instead of parsing 51 MB. That sidecar is gated on
mtime only, with no schema: its format has never changed, but if it ever does
it needs the same treatment `timeline.rs` gives its own.

`test_support.rs` — `#[cfg(test)]` only. A throwaway recording store on disk
(`recording_fixture`) and a way to age a file (`filetime_set`), shared by the
tests of `timeline.rs` and `offsets.rs` because both exercise the sidecar
freshness checks.

`export.rs` — `record export`-style reports written to the user's home from a
JSON payload on stdin. Independent of the store: it never touches the
recordings directory. Ends by telling the desktop through `notify-send`, which
goes through `../bounded_child.rs`: spawning it without waiting left one zombie
per export, since nothing collected the exit status.

## Flow

Saving: producer → `save_session_data` → `prune_recordings` → a `.json` in the
store. The two sidecars are written lazily, on the first `timeline` or
`inspect` of that file, and are always best-effort: a read-only store still
replays, it just rebuilds them each time.

Replaying in the widget: `record timeline` for the chart, then one
`record inspect <path> <index> 25` per scrub position for the process table.

## Changing what a sample holds

Adding a series touches seven places, and missing one of them fails quietly
rather than loudly:

1. `HistorySample` in `src/tui/history/mod.rs` — the field, with
   `#[serde(default)]` so older recordings still load.
2. `HistoryState::record_snapshot` in `src/tui/history/record.rs` — filling it,
   and zeroing it when its `RecordingMask` flag is off.
3. `CollectionProfile::History` in `src/data/cpu/collection.rs` — the collector
   flag, if the data is gated. Without it the *live* History page keeps
   whatever the visible page happened to collect.
4. `RecordingMask::to_needs`, in the same file, and this one is the trap: while
   `plan.recording` is on, `CollectionPlan::needs` throws History's own needs
   away and uses the mask's instead. A flag that only item 3 sets is never
   collected during a recording, which is the one case it was added for. Check
   whether the reading rides on a device list, too: disk and GPU temperatures
   need `disks` and `gpu` on, so `to_needs` turns those on for `temp`.
5. `recordingMask` in `BarWidget.qml` — the widget's picker reaches the
   collector only through this string, and the collector ignores a name it does
   not know, so an omission here reads as "the user unticked it".
6. `timeline_sample` here, plus a `TIMELINE_SCHEMA` bump and the matching
   `timelineSchema` in `HistoryPage.qml`.
7. `sampleFromSnapshot` in `Panel.qml`, so widget-made recordings carry it too.
   The two producers disagree on shape already; do not widen the gap.

## Limites e permissoes

- `record save` aceita no maximo 256 MiB de payload de uma vez
  (`MAX_SAVE_PAYLOAD_BYTES`). O payload e lido inteiro para uma `String` e
  depois vira `serde_json::Value`, que custa varias vezes o tamanho do JSON;
  sem teto, o span de 1440 minutos que o widget oferece chega a ~1,3 GB e mata
  o processo pelo OOM. **O teto fica abaixo do span maximo oferecido**: uma
  gravacao de mais de ~4 h falha com mensagem em vez de morrer calada.
- Gravacoes, sidecars e relatorios sao escritos com modo `0600`. Eles carregam
  a linha de comando completa de cada processo, e um token passado como
  argumento nao pode ficar legivel para a maquina inteira.
- `record get` sai em fluxo, sem copiar a gravacao inteira para a memoria.

## `spool.rs` — a gravacao enquanto ela acontece

O widget guardava a gravacao inteira como array JS dentro do processo do shell
do Omarchy. Medido: **116 KB de RAM por amostra**, contra ~16 KB da mesma
amostra em JSON, porque o motor de JS infla ~7x. Um span de 24 h sao 86.400
amostras, ou **~10 GB dentro do shell**. Quando isso estoura nao morre o
perfo: morre a sessao grafica.

`spool.rs` troca isso por um arquivo NDJSON append-only, uma amostra por linha,
escrito conforme a amostra chega:

- `record append <token>` le amostras da stdin, uma por linha, valida cada uma
  e acrescenta ao spool. Linha com mais de 4 MiB e recusada; o teto e checado
  enquanto a linha e lida, porque `read_line` ja teria crescido o buffer antes
  de alguem poder conferir.
- `record finish <token> <segundos> [foco]` fecha o spool num `rec-*.json`
  normal, em fluxo. Conta as amostras numa passada (o cabecalho leva
  `sample_count` antes do array), depois copia linha a linha.
- `record discard <token>` joga fora uma gravacao em andamento.
- `record window <token> <indice> <janela>` devolve uma faixa de amostras do
  spool no mesmo formato que `record inspect`, para o consumidor no widget nao
  precisar saber de onde a fatia veio. E o que faz o scrub da gravacao em
  andamento alcancar o inicio dela sem a gravacao estar em RAM.

Ao lado do spool anda um indice, `.spool-<token>.idx`: um u64 little-endian por
amostra com o offset onde a linha dela comeca. O `SpoolWriter` esvazia os dois
arquivos a cada amostra em vez de deixar o `BufWriter` decidir: o indice
escreve 8 bytes por amostra e nunca enchia os 8 KB do buffer, entao numa
gravacao real de 150 amostras o `.ndjson` tinha 2,4 MB e o `.idx` tinha ZERO.
Isso deixava `record window` cego numa gravacao viva e fazia uma queda do
processo levar o indice inteiro. A 1 amostra por segundo o buffer nao estava
comprando nada. Sem ele, ler a amostra 30.000
custaria varrer o arquivo. Uma amostra ilegivel e pulada em vez de derrubar a
janela, porque o spool esta sendo escrito agora e a ultima linha pode estar
pela metade.

O spool nasce com ponto no nome (`.spool-<token>.ndjson`), entao nunca aparece
em `record list`, cujo filtro exige prefixo `rec-`. O token nomeia um arquivo e
vem do widget, entao e validado como entrada nao confiavel: 1 a 64 caracteres
de `[A-Za-z0-9_-]`. Spool de widget que morreu no meio e varrido depois de 6 h
pelo `prune_recordings`.

O arquivo final e identico ao que `record save` produz, e o teste afirma isso
parseando o resultado como `RecordingPayload`.

**Medido**, mesmas 10.000 amostras (121 MB) pelos dois caminhos:

| caminho | pico de RSS |
| --- | --- |
| `record save` (antigo) | 1.356 MB |
| `record finish` (spool) | **3 MB** |

Com 4x o tamanho (485 MB de spool), o pico do `finish` continua em 3 MB: o
custo e de uma amostra, nao da gravacao. O limite passa a ser disco.

Medido tambem no caminho real, 40.000 amostras (485 MB): `record append` com
pico de 3 MB, `record window` no indice 30.000 com pico de 4 MB.

## O que fica em RAM, e por que

A amostra cheia custa 116 KB de RAM como objeto JS, e quase tudo e a lista de
processos. A mesma amostra reduzida pelo `timeline_sample` (281 bytes em JSON)
custa **231 bytes** em RAM. Dai o desenho: a serie de numeros que desenha as
barras fica em RAM (20 MB para 24 h), e as listas de processo ficam no disco,
chegando por janela conforme o usuario navega.

## Como o spool e testado

As funcoes publicas (`append_samples`, `finish_recording`, `window_from_spool`,
`discard_spool`) so resolvem a configuracao e a stdin reais e delegam para
variantes `_in` que recebem o diretorio e o leitor por parametro. E a mesma
convencao de `save_session_data_in`, e e o que torna o caminho testavel sem
mexer em variavel de ambiente dentro de teste que roda em paralelo.

Os sete testes cobrem: o ida e volta append-em-lotes mais finish (que e o
caminho que o widget usa), amostra que nao e objeto JSON, a linha unica acima
do teto de 4 MiB, a janela nas pontas e fora da faixa, spool que ainda nao
existe, descarte presente e ausente, e o sweep levando o spool abandonado sem
levar o da gravacao viva.

Cada um foi provado por mutacao: sete mutacoes no codigo de producao, cada uma
pega pelo teste que afirma aquele comportamento. Passar nao prova nada; pegar a
mutacao prova.
