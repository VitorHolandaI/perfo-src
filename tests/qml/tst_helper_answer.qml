import QtQuick
import Quickshell
import Quickshell.Io

// O teto de resposta tem que morder ANTES de qualquer buffer de linha, e uma
// resposta grande tem que ser rejeitada inteira.
//
// A diferenca observavel entre as duas coisas: com `splitMarker: ""` o parser
// entrega chunks crus e o estouro e detectado enquanto o helper ainda escreve;
// com o marcador padrao nada chega ao QML enquanto nao houver `\n`, o parser
// guarda tudo, e no EOF despeja o resto como uma linha so. Nesse caso o teto
// tambem dispara, mas tarde e depois de a memoria ja ter sido consumida, que e
// exatamente o que o revisor apontou. Por isso o caso afirma sobre o
// `running` do processo no instante do estouro, e nao so sobre o estouro.
//
// O produtor escreve 8 MB sem um unico `\n`, em fatias, por alguns segundos.
ShellRoot {
  id: test

  property var failures: []
  property var answer: null
  property int overflowSignals: 0
  property bool runningAtOverflow: false
  property bool exited: false

  Verdict { id: judge }

  Process {
    id: flood
    command: ["sh", "-c",
              "i=0; while [ $i -lt 40 ]; do head -c 200000 /dev/zero | tr '\\0' 'a'; sleep 0.1; i=$((i+1)); done"]
    onExited: function(exitCode, exitStatus) {
      test.exited = true
      check.start()
    }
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
    test.answer = comp.createObject(test, {
      process: flood, label: "flood", maxBytes: 100000
    })
    if (!test.answer) {
      test.failures.push("HelperAnswer nao instanciou")
      judge.report("helper-answer-cap", test.failures)
      return
    }
    test.answer.overflow.connect(function(label) {
      test.overflowSignals += 1
      test.runningAtOverflow = flood.running
    })
    flood.stdout = test.answer
    flood.running = true
    giveUp.start()
  }

  Timer {
    id: check
    interval: 300
    repeat: false
    onTriggered: {
      giveUp.stop()
      if (!test.answer.overflowed) {
        test.failures.push("teto nao detectou 8 MB sem newline")
      }
      if (!test.runningAtOverflow) {
        test.failures.push("estouro so foi visto depois do helper terminar: o teto "
                           + "esta atras do buffer de linha, nao na frente dele")
      }
      if (test.answer.text.length !== 0) {
        test.failures.push("resposta grande foi truncada em vez de rejeitada: "
                           + test.answer.text.length + " bytes sobraram")
      }
      if (test.overflowSignals !== 1) {
        test.failures.push("overflow avisado " + test.overflowSignals
                           + " vez(es), esperado 1")
      }
      judge.report("helper-answer-cap", test.failures)
    }
  }

  Timer {
    id: giveUp
    interval: 20000
    repeat: false
    onTriggered: {
      test.failures.push("o produtor nao terminou (exited=" + test.exited + ")")
      judge.report("helper-answer-cap", test.failures)
    }
  }
}
