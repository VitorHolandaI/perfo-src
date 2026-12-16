"""Prova que cada caso de tests/qml discrimina.

Um teste que passa sem exercitar nada e pior que teste nenhum: ele da
confianca falsa. Dois casos desta suite passaram por engano antes desta
checagem existir (um exportReport que retornava em "No history to export"
antes de chegar no helper, e um teto de resposta que o EOF do SplitParser
satisfazia sozinho). Aqui cada caso tem uma mutacao que quebra exatamente o
mecanismo que ele afirma cobrir; se o caso continuar passando com a mutacao
aplicada, ele nao esta medindo nada.

Uso: python3 tests/qml/mutations.py   (precisa de sessao Wayland, como run.sh)
Sai 1 se algum caso sobreviver a sua mutacao.
"""

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUN = str(pathlib.Path(__file__).resolve().parent / "one_case.sh")

# (caso, tree, arquivo, trecho original, trecho mutado, o que a mutacao quebra)
MUTATIONS = [
 ("tst_record_mask.qml", "root", "HistoryPage.qml",
  "      recordTemp = false\n    } else {",
  "      recordTemp = true\n    } else {",
  "ramo liga-tudo deixa recordTemp ligado quando devia desligar"),

 ("tst_save_current.qml", "root", "HistoryPage.qml",
  '''    if (loadedSessionId.length > 0) {
      sessionNotification = "Session already saved - use EXPORT"''',
  '''    if (false) {
      sessionNotification = "Session already saved - use EXPORT"''',
  "guarda de sessao carregada removida"),

 ("tst_fetch_guard.qml", "nobin", "HistoryPage.qml",
  "    onSettled: function(reason) { historyPage.releaseFetchGuard(reason) }\n",
  "",
  "o settled do inspect nao libera mais o guard"),

 ("tst_export_settles.qml", "nobin", "HistoryPage.qml",
  "    onSettled: function(reason) { historyPage.reportSettledExport(reason) }\n",
  "",
  "o export nao reporta mais quando o deadline resolve"),

 ("tst_process_deadline.qml", "root", "ProcessDeadline.qml",
  "      deadline.process.signal(9)",
  "      // mutacao: sem escalonamento",
  "sem SIGKILL, so o TERM que o filho ignora"),

 ("tst_process_deadline_failed_start.qml", "root", "ProcessDeadline.qml",
  '''      if (deadline.phase === "idle") {
        console.warn("perfo: " + deadline.label + " never started")
        deadline.finish("never-started")
        deadline.phase = "idle"
        return
      }''',
  "      // mutacao: start que falha nao e resolvido",
  "stop sem run nao virava never-started"),

 ("tst_helper_answer.qml", "root", "HelperAnswer.qml",
  '  splitMarker: ""',
  '  splitMarker: "\\n"',
  "teto volta a depender do buffer de linha"),

 ("tst_helper_answer_reset.qml", "root", "HelperAnswer.qml",
  """  property Connections watch: Connections {
    target: answer.process
    function onStarted() { answer.reset() }
  }""",
  "  // mutacao: sem auto-reset",
  "resposta nao e zerada no start do processo"),
 ("tst_dash_temperatures.qml", "root", "Panel.qml",
  "    var hottest = root.snapshot ? root.hottestOf(root.gpus(), \"temperature_c\") : null",
  "    var hottest = root.snapshot && root.gpus().length > 0 ? root.gpus()[0].temperature_c : null",
  "a linha do dash mostra a primeira GPU em vez da mais quente"),

 ("tst_dash_temperatures.qml", "root", "Panel.qml",
  '    return hottest === null ? "" : root.coolingLabel("GPU", hottest)',
  '    return root.coolingLabel("GPU", hottest)',
  "GPU sem sensor volta a ocupar a linha com --"),

 ("tst_dash_temperatures.qml", "root", "Panel.qml",
  "    return whole === null ? name + \" --\" : name + \" \" + whole + \"C\"",
  "    return name + \" \" + (whole === null ? 0 : whole) + \"C\"",
  "sensor ausente vira 0C em vez de --"),

 ("tst_dash_temperatures.qml", "root", "Panel.qml",
  "    return isFinite(n) ? Math.round(n) : null",
  "    return isFinite(n) ? Math.floor(n) : null",
  "temperatura truncada em vez de arredondada"),

 ("tst_save_result_not_stale.qml", "root", "HistoryPage.qml",
  '      saveRecordingProc.lastSavedPath = ""\n      saveRecordingProc.lastSavedId = ""\n      saveRecordingProc.lastSavedDuration = ""\n',
  '',
  "resultado da gravacao anterior sobrevive para a seguinte"),

 ("tst_spool_keeps_ram_flat.qml", "root", "HistoryPage.qml",
  "  function reducedSample(s) {\n    return {",
  "  function reducedSample(s) {\n    return s\n    return {",
  "a reducao devolve a amostra cheia, com a lista de processos que custa "
  "116 KB de RAM, que e justamente o que ela existe para tirar"),

 ("tst_spool_commands.qml", "root", "HistoryPage.qml",
  "    var recording = historyPage.spoolToken.length > 0",
  "    var recording = false",
  "a janela do scrub volta a sair por `record inspect` durante a gravacao, "
  "quando a gravacao ainda nao e um rec-*.json e nao existe arquivo para ler"),

 ("tst_custom_span_limits.qml", "root", "HistoryPage.qml",
  "    if (!isNaN(num) && num >= 1 && num <= 1440 && /^\\d+$/.test(str)) {",
  "    if (!isNaN(num) && num >= 1 && num <= 120 && /^\\d+$/.test(str)) {",
  "o span custom passa a recusar acima de 120 min, que era justamente a "
  "suspeita de teto baixo"),
]

def run(case, tree):
    out = subprocess.run([RUN, case, tree], capture_output=True, text=True, timeout=180)
    return out.stdout.strip() or out.stderr.strip()[:80]

fails = []
for case, tree, fname, old, new, what in MUTATIONS:
    f = ROOT / fname
    orig = f.read_text()
    if orig.count(old) != 1:
        print(f"PULADO  {case}: trecho de mutacao nao unico em {fname} ({orig.count(old)})")
        fails.append(case)
        continue
    f.write_text(orig.replace(old, new))
    try:
        got = run(case, tree)
    finally:
        f.write_text(orig)
    ok = got != "RESULT PASS"
    print(f"{'OK     ' if ok else 'FURADO '} {case:<42} mutado -> {got:<14} ({what})")
    if not ok:
        fails.append(case)

print()
print("TESTES QUE NAO DISCRIMINAM:", fails if fails else "nenhum")
sys.exit(1 if fails else 0)
