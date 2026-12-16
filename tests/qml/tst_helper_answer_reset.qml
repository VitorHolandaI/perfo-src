import QtQuick
import Quickshell
import Quickshell.Io

// A resposta de uma execucao nao pode grudar na da seguinte.
//
// `refreshRecordings()` e chamado do Component.onCompleted, do onVisibleChanged
// e depois de salvar ou apagar, entao duas execucoes se sobrepoem na pratica.
// Com o buffer zerado por quem pede em vez de no start do processo, a segunda
// saida grudava na primeira e o `[...][...]` nao parseava. Pego rodando o
// widget de verdade: "Failed to parse recordings list".
ShellRoot {
  id: test

  property var failures: []
  property var answer: null
  property int runs: 0

  Verdict { id: judge }

  Process {
    id: twice
    onExited: function(exitCode, exitStatus) {
      test.runs += 1
      if (test.runs === 1) {
        twice.command = ["echo", "second"]
        twice.running = true
        return
      }
      check.start()
    }
  }

  Component.onCompleted: {
    var comp = Qt.createComponent(
      "file://" + (Quickshell.env("PERFO_ROOT") || "") + "/HelperAnswer.qml",
      Component.PreferSynchronous)
    if (comp.status === Component.Error) {
      test.failures.push("HelperAnswer nao carregou: " + comp.errorString())
      judge.report("helper-answer-reset", test.failures)
      return
    }
    test.answer = comp.createObject(test, { label: "twice", process: twice })
    if (!test.answer) {
      test.failures.push("HelperAnswer nao instanciou")
      judge.report("helper-answer-reset", test.failures)
      return
    }
    twice.stdout = test.answer
    twice.command = ["echo", "first"]
    twice.running = true
    giveUp.start()
  }

  Timer {
    id: check
    interval: 400
    repeat: false
    onTriggered: {
      giveUp.stop()
      if (test.answer.text.indexOf("first") !== -1) {
        test.failures.push("a resposta anterior grudou na nova: '"
                           + test.answer.text.replace(/\n/g, "\\n") + "'")
      }
      if (test.answer.text.indexOf("second") === -1) {
        test.failures.push("a resposta nova nao chegou: '"
                           + test.answer.text.replace(/\n/g, "\\n") + "'")
      }
      judge.report("helper-answer-reset", test.failures)
    }
  }

  Timer {
    id: giveUp
    interval: 5000
    repeat: false
    onTriggered: {
      test.failures.push("as duas execucoes nao terminaram (runs=" + test.runs + ")")
      judge.report("helper-answer-reset", test.failures)
    }
  }
}
