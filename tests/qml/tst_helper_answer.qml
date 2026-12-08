import QtQuick
import Quickshell
import Quickshell.Io

// The reply ceiling has to bite before any line buffering, and an oversized
// reply has to be rejected whole.
//
// 2 MiB with no newline in it: a SplitParser on the default "\n" marker hands
// QML nothing until EOF, so a per-line ceiling never gets a say and the parser
// holds the whole thing. Clearing the buffer on overflow is just as wrong: the
// helper keeps writing, the buffer fills again from the middle of the reply,
// and that tail is handed to JSON.parse as if it were the answer.
ShellRoot {
  id: test

  property var failures: []
  property var answer: null
  property int overflowSignals: 0

  Verdict { id: judge }

  Process {
    id: flood
    command: ["sh", "-c", "head -c 2000000 /dev/zero | tr '\\0' 'a'"]
  }

  Component.onCompleted: {
    var comp = Qt.createComponent(
      "file://" + (Quickshell.env("PERFO_ROOT") || "") + "/HelperAnswer.qml",
      Component.PreferSynchronous)
    if (comp.status === Component.Error) {
      test.failures.push("HelperAnswer nao carregou: " + comp.errorString())
      judge.report("helper-answer-cap", test.failures)
      return
    }
    test.answer = comp.createObject(test, { process: flood, label: "flood", maxBytes: 100000 })
    if (!test.answer) {
      test.failures.push("HelperAnswer nao instanciou")
      judge.report("helper-answer-cap", test.failures)
      return
    }
    test.answer.overflow.connect(function(label) { test.overflowSignals += 1 })
    flood.stdout = test.answer
    flood.running = true
    check.start()
  }

  Timer {
    id: check
    interval: 4000
    repeat: false
    onTriggered: {
      if (!test.answer.overflowed) {
        test.failures.push("teto nao detectou 2 MiB sem newline")
      }
      if (test.answer.text.length !== 0) {
        test.failures.push("resposta grande foi truncada em vez de rejeitada: "
                           + test.answer.text.length + " bytes sobraram")
      }
      if (test.overflowSignals !== 1) {
        test.failures.push("overflow avisado " + test.overflowSignals
                           + " vez(es), esperado 1")
      }
      if (test.answer.text.length === 0 && test.answer.overflowed) {
        test.answer.reset()
        if (test.answer.overflowed || test.answer.text.length !== 0) {
          test.failures.push("reset() nao limpou o estado para a proxima resposta")
        }
      }
      judge.report("helper-answer-cap", test.failures)
    }
  }
}
