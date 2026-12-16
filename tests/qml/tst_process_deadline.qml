import QtQuick
import Quickshell
import Quickshell.Io

// A helper that outlives its budget must actually die.
//
// `running = false` asks for SIGTERM and nothing more: a child that ignores it
// keeps running, `running` stays true and `exited` is never raised, so the page
// guard the deadline exists to release is held for the life of the shell.
// Proven with `sh -c "trap '' TERM; sleep 600"` against quickshell 0.3.2.
ShellRoot {
  id: test

  property var failures: []
  property var deadline: null
  property string settledReason: ""
  property bool sawExit: false

  Verdict { id: judge }

  Process {
    id: stubborn
    command: ["sh", "-c", "trap '' TERM; sleep 600"]
    onExited: function(exitCode, exitStatus) { test.sawExit = true }
  }

  Component.onCompleted: {
    var comp = Qt.createComponent(
      "file://" + (Quickshell.env("PERFO_ROOT") || "") + "/ProcessDeadline.qml",
      Component.PreferSynchronous)
    if (comp.status === Component.Error) {
      test.failures.push("ProcessDeadline nao carregou: " + comp.errorString())
      judge.report("process-deadline-escalates", test.failures)
      return
    }
    test.deadline = comp.createObject(test, {
      process: stubborn, label: "stubborn", budgetMs: 600, graceMs: 400
    })
    if (!test.deadline) {
      test.failures.push("ProcessDeadline nao instanciou")
      judge.report("process-deadline-escalates", test.failures)
      return
    }
    test.deadline.settled.connect(function(reason) { test.settledReason = reason })
    stubborn.running = true
    check.start()
  }

  Timer {
    id: check
    interval: 3000
    repeat: false
    onTriggered: {
      if (stubborn.running) {
        test.failures.push("processo sobreviveu ao deadline: TERM sozinho nao mata")
      }
      if (!test.sawExit) {
        test.failures.push("nenhum exited: o guard da pagina nunca seria liberado")
      }
      if (test.settledReason !== "killed") {
        test.failures.push("settled esperado 'killed', veio '" + test.settledReason + "'")
      }
      judge.report("process-deadline-escalates", test.failures)
    }
  }
}
