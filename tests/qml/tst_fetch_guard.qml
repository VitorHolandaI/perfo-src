import QtQuick

// A helper that cannot start must still release the replay guard, end to end.
// The bug this protects against: isFetchingWindow is set before `record inspect`
// and cleared only in onExited. A binary that fails to start raises no exited.
// The inspect ProcessDeadline settles that window and HistoryPage releases the
// guard from its `settled`; this case covers the two wired together.
// run.sh points PERFO_ROOT at a tree without bin/perfo on purpose.
Harness {
  id: test

  property var failures: []

  Timer {
    id: afterBudget
    interval: 2500
    repeat: false
    onTriggered: {
      var page = test.page
      if (page.isFetchingWindow) {
        test.failures.push("guard continua preso depois do orcamento")
      }
      if (page.sessionNotification.length === 0) {
        test.failures.push("guard liberado sem aviso")
      }
      test.verdict("fetch-guard-failed-start", test.failures)
    }
  }

  onReady: {
    var page = test.page
    // Shorter budget so the case does not wait the production 16 s.
    if ("inspectBudgetMs" in page) page.inspectBudgetMs = 800

    page.loadedSessionPath = "/tmp/perfo-regression-does-not-exist.json"
    page.fetchProcessWindow(0)
    if (!page.isFetchingWindow) test.failures.push("o guard nem chegou a ser armado")

    afterBudget.start()
  }
}
