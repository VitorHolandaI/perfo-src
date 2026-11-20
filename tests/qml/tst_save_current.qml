import QtQuick

// "+ SAVE CURRENT" with a saved session loaded must not write a copy.
// The bug this protects against: saveCurrentSession() saved `loadedHistory`,
// which comes from the timeline sidecar and carries top_process instead of the
// process table, so the copy silently lost every process row.
Harness {
  id: test

  property var failures: []

  // Shape of a schema-3 timeline sample: scalar series plus top_process.
  function timelineSample() {
    return {
      timestamp: "12:00:00", cpu: 10, mem: 20, io_mb: 0.1, gpu: 0,
      read_bps: 0, write_bps: 0, net_rx_bps: 0, net_tx_bps: 0, net_rate: 0,
      top_process: "firefox"
    }
  }

  onReady: {
    var page = test.page
    page.loadedSessionId = "rec-20260101-000000"
    page.loadedSessionPath = "/tmp/rec-20260101-000000.json"
    page.loadedHistory = [test.timelineSample(), test.timelineSample()]
    page.sessionNotification = ""

    var saved = page.saveCurrentSession()

    if (saved !== false) test.failures.push("aceitou re-salvar a sessao carregada")
    if (page.sessionNotification.length === 0) {
      test.failures.push("recusou sem dizer nada")
    } else if (!/export/i.test(page.sessionNotification)) {
      test.failures.push("mensagem nao aponta para EXPORT: '" + page.sessionNotification + "'")
    }

    // The other half of the contract: the live buffer must still be saveable.
    page.jumpToLive()
    test.panel.historyBuffer = [{ timestamp: "12:00:01", cpu: 5, mem: 10, io_mb: 0,
                                  gpu: 0, read_bps: 0, write_bps: 0, net_rx_bps: 0,
                                  net_tx_bps: 0, net_rate: 0, processes: [] }]
    if (page.saveCurrentSession() !== true) {
      test.failures.push("recusou salvar o buffer ao vivo")
    }

    test.verdict("save-current-loaded-session", test.failures)
  }
}
