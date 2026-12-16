import QtQuick
import Quickshell
import Quickshell.Io

// A deadline must settle a start that never happened.
//
// A missing binary flips `running` true and then back to false without raising
// `exited` (quickshell only warns), so a deadline bound to `process.running`
// disarms itself instead of firing and nobody ever hears about it.
ShellRoot {
  id: test

  property var failures: []
  property var deadline: null
  property string settledReason: ""

  Verdict { id: judge }

  Process {
    id: missing
    command: ["/nonexistent/perfo-helper-that-is-not-here"]
  }

  Component.onCompleted: {
    var comp = Qt.createComponent(
      "file://" + (Quickshell.env("PERFO_ROOT") || "") + "/ProcessDeadline.qml",
      Component.PreferSynchronous)
    if (comp.status === Component.Error) {
      test.failures.push("ProcessDeadline nao carregou: " + comp.errorString())
      judge.report("process-deadline-failed-start", test.failures)
      return
    }
    test.deadline = comp.createObject(test, {
      process: missing, label: "missing", budgetMs: 600, graceMs: 400
    })
    if (!test.deadline) {
      test.failures.push("ProcessDeadline nao instanciou")
      judge.report("process-deadline-failed-start", test.failures)
      return
    }
    test.deadline.settled.connect(function(reason) { test.settledReason = reason })
    missing.running = true
    check.start()
  }

  Timer {
    id: check
    interval: 2500
    repeat: false
    onTriggered: {
      if (test.settledReason !== "never-started") {
        test.failures.push("settled esperado 'never-started', veio '"
                           + test.settledReason + "'")
      }
      judge.report("process-deadline-failed-start", test.failures)
    }
  }
}
