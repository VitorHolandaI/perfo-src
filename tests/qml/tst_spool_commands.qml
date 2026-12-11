import QtQuick

// O scrub da gravacao em andamento le do disco: durante a gravacao a lista de
// processos esta no spool, nao num rec-*.json, entao a janela tem que sair
// pelo `record window <token>`. Fora da gravacao continua `record inspect`.
//
// Tambem afirma o fecho: `record finish` leva o token e a contagem, e o token
// e soltado, para uma gravacao nao fechar o spool da seguinte.
Harness {
  id: test

  property var failures: []

  onReady: {
    var page = test.page

    // --- janela durante a gravacao ---
    page.spoolToken = "s12345"
    page.isFetchingWindow = false
    page.fetchProcessWindow(777)
    var cmd = page.inspectProc.command
    if (cmd.indexOf("window") < 0) {
      test.failures.push("gravando, a janela deveria vir do spool: " + JSON.stringify(cmd))
    }
    if (cmd.indexOf("s12345") < 0) {
      test.failures.push("o comando da janela nao leva o token: " + JSON.stringify(cmd))
    }
    if (cmd.indexOf("777") < 0) {
      test.failures.push("o comando da janela nao leva o indice pedido: " + JSON.stringify(cmd))
    }
    page.inspectProc.running = false

    // --- janela fora da gravacao ---
    page.spoolToken = ""
    page.loadedSessionPath = "/tmp/rec-antiga.json"
    page.isFetchingWindow = false
    page.fetchProcessWindow(5)
    var cmd2 = page.inspectProc.command
    if (cmd2.indexOf("inspect") < 0) {
      test.failures.push("sem gravacao, a janela deveria usar inspect: " + JSON.stringify(cmd2))
    }
    if (cmd2.indexOf("/tmp/rec-antiga.json") < 0) {
      test.failures.push("inspect nao recebeu o caminho da sessao carregada")
    }
    page.inspectProc.running = false

    // --- fecho ---
    page.spoolToken = "s999"
    page.pendingSpoolSamples = []
    page.finishSpooledSession(1234)
    var fin = page.saveRecordingProc.command
    if (fin.indexOf("finish") < 0) {
      test.failures.push("o fecho nao usa `record finish`: " + JSON.stringify(fin))
    }
    if (fin.indexOf("s999") < 0) {
      test.failures.push("o fecho nao leva o token: " + JSON.stringify(fin))
    }
    if (fin.indexOf("1234") < 0) {
      test.failures.push("o fecho nao leva a contagem de amostras: " + JSON.stringify(fin))
    }
    // Sem isto, a gravacao seguinte fecharia o spool desta.
    if (page.spoolToken !== "") {
      test.failures.push("o token sobreviveu ao fecho: " + page.spoolToken)
    }
    page.saveRecordingProc.running = false

    test.verdict("spool-commands", test.failures)
  }
}
