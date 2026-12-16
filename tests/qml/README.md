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
  `page` (a `HistoryPage`). Delega o veredito ao `Verdict.qml`.
  `setDetailSnapshot(s)` alimenta o painel com o snapshot que viria do shell,
  para um caso poder escolher os números que a página desenha.
- `Verdict.qml` — imprime `RESULT PASS|FAIL <caso> :: <motivos>`, que é o
  contrato com o `run.sh`. Fica separado do `Harness` porque os casos de
  componente não carregam o painel.
- `tst_record_mask.qml` — o atalho "selecionar tudo" precisa ciclar
  ALL → um subsistema → ALL. Protege contra esquecer uma flag no ramo "liga
  tudo", que deixava `recordTemp` desligado para sempre.
- `tst_save_current.qml` — "+ SAVE CURRENT" com sessão carregada não pode
  gravar. O buffer de uma sessão carregada é o timeline (`top_process`, sem
  `processes`), então re-salvar gerava cópia sem tabela de processos. Também
  cobre o caso oposto: o buffer ao vivo continua salvável.
- `tst_fetch_guard.qml` — `isFetchingWindow` tem que ser liberado mesmo quando o
  helper não inicia. Rodado contra a cópia sem binário: `onExited` nunca chega,
  então quem libera o guard é o `settled` do `ProcessDeadline` do inspect. Este
  caso cobre os dois ligados, de ponta a ponta.
- `tst_process_deadline.qml` — um helper que estoura o prazo tem que morrer de
  fato. Instancia o `ProcessDeadline.qml` direto contra
  `sh -c "trap '' TERM; sleep 600"`: `running = false` manda só SIGTERM, que
  esse filho ignora, então o caso falha se não houver escalonamento para
  SIGKILL via `Process.signal(9)`.
- `tst_process_deadline_failed_start.qml` — um start que falha não produz
  `exited` nem borda de subida em `running`, só um `runningChanged(false)`
  solitário. O caso exige que o deadline traduza isso em
  `settled("never-started")`, que é o que libera o guard de quem chamou.
- `tst_helper_answer.qml` — o teto de resposta tem que valer antes de qualquer
  buffer de linha, e uma resposta grande tem que ser rejeitada inteira. Joga
  2 MiB sem nenhum `\n` no `HelperAnswer.qml`: com o `splitMarker` padrão o
  parser guardaria tudo e o teto nunca seria consultado; zerar o buffer no
  estouro também não serve, porque ele volta a encher do meio da resposta e
  esse rabo chega no `JSON.parse` como se fosse a resposta.
- `tst_dash_temperatures.qml` — a faixa do dash mostra CPU e GPU na linha dos
  coolers. Afirma três coisas que uma implementação descuidada erra: o valor é
  arredondado e não truncado (47.6 vira 48C), a GPU escolhida é a mais quente e
  não a primeira, e sensor ausente vira `--` e não `0C`. Lê
  `dashCpuTempText`/`dashGpuTempText` em vez do `text` dos elementos porque um
  `id` que nada no `Panel.qml` referencia é otimizado fora e não existe de fora.
  Cobre também os dois jeitos de não haver GPU, sem sensor e sem device: nos
  dois o campo sai da linha em vez de virar uma coluna de `--` permanente.
  Temperatura de disco não entra: o perfil Dashboard não coleta.
- `tst_save_result_not_stale.qml` — `lastSavedPath/Id/Duration` sobrevivem
  entre execuções do helper, então uma gravação que sai com código 0 mas cuja
  resposta não parseia anunciava a duração da anterior e recarregava a sessão
  anterior. Zera no `started` do processo, não em quem pede, mesma lição do
  `tst_helper_answer_reset`. A primeira versão deste caso **passou sob mutação**:
  ela mandava salvar de verdade, e uma gravação que dá certo sobrescreve os três
  valores sozinha. Agora o processo é trocado por um `sh -c "echo ..."` que sai
  com 0 e não parseia, e o caso ainda afirma que o helper chegou a sair com 0,
  para não poder passar sem exercitar o caminho.
- `tst_helper_answer_reset.qml` — a resposta de uma execução não pode grudar na
  da seguinte. `refreshRecordings()` é chamado de quatro lugares, então duas
  execuções se sobrepõem na prática; com o buffer zerado por quem pede, o
  `[...][...]` não parseava. Foi pego rodando o widget de verdade, não aqui, e
  o teste existe para que não volte.
- `tst_spool_keeps_ram_flat.qml` — a gravação não mora mais em RAM. A amostra
  cheia custa 116 KB como objeto JS, quase tudo lista de processos; a reduzida
  custa 231 bytes (ambos medidos comparando `VmHWM` de dois quickshell). O caso
  afirma as duas metades: `processes` não sobrevive à redução, e todo campo que
  a página desenha sobrevive. A lista de campos veio de grep na própria página,
  não de memória.
- `tst_spool_commands.qml` — durante a gravação a lista de processos está no
  spool, então a janela do scrub sai por `record window <token>`; fora da
  gravação continua `record inspect <arquivo>`. Também afirma que o fecho usa
  `record finish` com token e contagem, e que o token é soltado — sem isso uma
  gravação fecharia o spool da seguinte.
- `tst_export_settles.qml` — um helper que não inicia não pode deixar o usuário
  no silêncio. `exportReport()` só avisa em `onExited`, e um start que falha não
  produz `exited`: o clique em EXPORT não dizia nada. Rodado contra a cópia sem
  binário. O caso afirma antes que o `exportReport` chegou no helper, porque com
  `activeHistory` vazio ele retorna em "No history to export" e o teste passaria
  sem exercitar nada.
- `one_case.sh` — roda um caso só e imprime a linha `RESULT`. Existe para o
  `mutations.py`; para rodar a suíte use o `run.sh`.
O `run.sh` descobre os casos por glob `tst_*.qml`, com piso de 12. A lista
escrita à mão que estava ali ficou para trás de dois casos novos e a suíte
reportou `ok` tendo pulado os dois: verde que não olhou nada é pior que
vermelho. É o mesmo defeito que os digests do `bundle.json` e a lista do
`qmllint` no CI já tiveram, e por isso o piso existe — um glob que não casa
nada passaria calado.

- `tst_custom_span_limits.qml` — o span custom aceita até 1440 min (24 h), não
  120. Existe porque o limite real não estava afirmado em lugar nenhum, e uma
  recusa silenciosa é indistinguível de um teto baixo para quem está usando.
  Também afirma que acima do teto o usuário é avisado, em vez de nada
  acontecer.

- `mutations.py` — prova que cada caso discrimina. Para cada um aplica uma
  mutação que quebra o mecanismo que ele afirma cobrir e exige que o caso fique
  vermelho. Dois casos desta suíte passavam por engano antes disso existir, um
  deles justamente o do teto de resposta: o EOF do `SplitParser` despeja o resto
  como uma linha final, então o teto disparava de qualquer jeito e o caso não
  media o que importava. Caso novo entra aqui no mesmo commit.
- `stubs/` — módulos `qs.Commons`/`qs.Ui` mínimos, só para o QML carregar.

## Como rodar

Precisa de sessão Wayland (é quickshell de verdade):

```sh
./tests/qml/run.sh          # a suite
python3 tests/qml/mutations.py   # prova que os casos discriminam
```

## Fluxo

Há dois formatos de caso. Os de página: `run.sh` → `quickshell -p tst_*.qml` →
`Harness.qml` carrega `Panel.qml` do `PERFO_ROOT` → o caso afirma sobre a
`HistoryPage` viva. Os de componente (`tst_process_deadline*`,
`tst_helper_answer`): sem `Harness`, o caso monta o componente sozinho com
`Qt.createComponent("file://$PERFO_ROOT/<Componente>.qml")` e orçamentos curtos,
porque o que está sob teste é o componente e não a página. Os dois terminam
igual: imprimem `RESULT`, e o `run.sh` mata o processo e traduz para código de
saída.
