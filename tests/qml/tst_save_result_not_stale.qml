import QtQuick

// lastSavedPath/Id/Duration sobrevivem entre execucoes do helper. Se uma
// gravacao seguinte sai com codigo 0 mas a resposta dela nao parseia, a pagina
// anunciava a duracao da ANTERIOR e carregava a sessao anterior. Zerar no
// `started` do processo, nao em quem pede, e a mesma licao do HelperAnswer:
// quem pede se sobrepoe, o processo nao.
Harness {
  id: test

  property var failures: []

  onReady: {
    var page = test.page

    page.saveRecordingProc.lastSavedPath = "/tmp/gravacao-anterior.json"
    page.saveRecordingProc.lastSavedId = "rec-ANTERIOR"
    page.saveRecordingProc.lastSavedDuration = "ANTERIOR"

    // O caso real e o unico que importa: o helper SAI COM 0 e a resposta nao
    // parseia. Uma gravacao que da certo sobrescreve os tres valores sozinha,
    // entao testar o caminho feliz nao mede nada (foi assim que esta primeira
    // versao passou sob mutacao).
    page.saveRecordingProc.command = ["sh", "-c", "echo isto-nao-e-json"]
    page.saveRecordingProc.payloadToSend = ""
    page.saveRecordingProc.running = true

    settle.start()
  }

  property Timer settle: Timer {
    interval: 3000
    repeat: false
    onTriggered: {
      var proc = test.page.saveRecordingProc
      if (proc.lastSavedDuration === "ANTERIOR") {
        test.failures.push("lastSavedDuration ainda e o da execucao anterior")
      }
      if (proc.lastSavedId === "rec-ANTERIOR") {
        test.failures.push("lastSavedId ainda e o da execucao anterior")
      }
      if (proc.lastSavedPath === "/tmp/gravacao-anterior.json") {
        test.failures.push("lastSavedPath ainda e o da execucao anterior")
      }
      if (String(test.page.sessionNotification).indexOf("ANTERIOR") >= 0) {
        test.failures.push("a pagina anunciou a duracao da execucao anterior")
      }
      // A prova de que o caso foi exercitado: o helper correu e saiu com 0.
      if (String(test.page.sessionNotification).indexOf("Saved") !== 0) {
        test.failures.push("o helper nao chegou a sair com 0; o caso nao foi exercitado")
      }
      test.verdict("save-result-not-stale", test.failures)
    }
  }
}
