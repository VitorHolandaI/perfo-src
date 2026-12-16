import QtQuick

// Um helper que nao inicia nao pode deixar o usuario no silencio.
//
// `exportReport()` so avisa em `onExited`, e um binario que falha ao iniciar
// nao produz `exited` nenhum: o clique em EXPORT nao dizia nada. O prazo do
// export agora resolve essa janela e reporta. Rodado contra a copia sem
// `bin/perfo`.
Harness {
  id: test

  property var failures: []

  onReady: {
    var page = test.page
    if ("exportBudgetMs" in page) page.exportBudgetMs = 700
    // activeHistory precisa ter algo, senao exportReport retorna antes de
    // chegar no processo e o caso passaria sem exercitar nada.
    page.history = [{ cpu: 1, mem: 1 }, { cpu: 2, mem: 2 }]
    page.exportReport()
    if (page.exportStatus.length > 0) {
      test.failures.push("exportReport nem chegou no helper: '"
                         + page.exportStatus + "'")
    }
    check.start()
  }

  Timer {
    id: check
    interval: 2500
    repeat: false
    onTriggered: {
      var page = test.page
      if (page.exportStatus.length === 0) {
        test.failures.push("export que nao iniciou nao avisou nada")
      }
      test.verdict("export-settles-failed-start", test.failures)
    }
  }
}
