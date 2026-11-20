# tests/qml

Casos de regressão da `HistoryPage.qml`, rodados sob `quickshell` contra os
arquivos reais do plugin.

## Por que existe

O plugin só carrega dentro do shell Omarchy: `Panel.qml` importa `qs.Commons` e
`qs.Ui`, que não são módulos instalados. Sem isso não há como exercitar a
`HistoryPage` fora da sessão do usuário. `stubs/` fornece o mínimo desses dois
módulos (`Style`, `Color`, `Panel`, `KeyboardPanel`, `PanelKeyCatcher`), então o
layout é falso mas o caminho de dados é o código de verdade — `Harness.qml`
carrega `PERFO_ROOT/Panel.qml` por URL, sem cópia.

## Arquivos

- `run.sh` — monta um `XDG_DATA_HOME` temporário (gravações de teste não caem em
  `~/.local/share`), cria uma cópia sem `bin/perfo` e roda cada caso, lendo a
  linha `RESULT` que o caso imprime. Sai 1 se qualquer caso falhar.
- `Harness.qml` — carrega o `Panel.qml` real, injeta o `hostWidget` e entrega
  `page` (a `HistoryPage`). Imprime `RESULT PASS|FAIL <caso>`, que é o contrato
  com o `run.sh`.
- `tst_record_mask.qml` — o atalho "selecionar tudo" precisa ciclar
  ALL → um subsistema → ALL. Protege contra esquecer uma flag no ramo "liga
  tudo", que deixava `recordTemp` desligado para sempre.
- `tst_save_current.qml` — "+ SAVE CURRENT" com sessão carregada não pode
  gravar. O buffer de uma sessão carregada é o timeline (`top_process`, sem
  `processes`), então re-salvar gerava cópia sem tabela de processos. Também
  cobre o caso oposto: o buffer ao vivo continua salvável.
- `tst_fetch_guard.qml` — `isFetchingWindow` tem que ser liberado mesmo quando o
  helper não inicia. Rodado contra a cópia sem binário: `onExited` nunca chega e
  o `ProcessDeadline` não arma, porque ele depende de `process.running`.
- `stubs/` — módulos `qs.Commons`/`qs.Ui` mínimos, só para o QML carregar.

## Como rodar

Precisa de sessão Wayland (é quickshell de verdade):

```sh
./tests/qml/run.sh
```

## Fluxo

`run.sh` → `quickshell -p tst_*.qml` → `Harness.qml` carrega `Panel.qml` do
`PERFO_ROOT` → o caso afirma sobre a `HistoryPage` viva → imprime `RESULT` →
`run.sh` mata o processo e traduz para código de saída.
