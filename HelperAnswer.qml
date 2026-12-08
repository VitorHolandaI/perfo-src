// Collects one helper reply under a byte ceiling.
//
// A `SplitParser` on the default "\n" marker hands QML a line at a time, so a
// reply with no newline in it is accumulated inside the parser with no ceiling
// at all and a per-line check never gets a say. An empty `splitMarker` turns
// the parser into a raw chunk feed instead (8 KiB then 64 KiB at a time,
// measured on quickshell 0.3.2), which is where a ceiling can be enforced.
//
// An oversized reply is rejected whole rather than truncated: clearing the
// buffer and carrying on means the buffer refills from the middle of the reply
// and that tail reaches JSON.parse as if it were the answer.
//
// Cases: tests/qml/tst_helper_answer.qml and
// tests/qml/tst_helper_answer_reset.qml.

import QtQuick
import Quickshell.Io

SplitParser {
  id: answer

  /// The helper whose stdout this collects. Clearing on `started` rather than
  /// where the caller asks for a run is what keeps two overlapping runs from
  /// concatenating: `refreshRecordings()` fires from Component.onCompleted,
  /// onVisibleChanged and after a save, and the glued `[...][...]` did not
  /// parse.
  required property var process

  /// A name for the log line, so an overrun says which helper produced it.
  property string label: "helper"

  /// A helper answers in one shot and `reset()` runs before each run, so this
  /// is a ceiling on ONE answer, not a ring over a stream. The honest worst
  /// case is `record timeline` on a long recording: 733 KB for two hours,
  /// growing linearly. 32 MiB is far above any real answer and still bounds a
  /// binary that is the wrong version, corrupt, or answering something else.
  property int maxBytes: 32 * 1024 * 1024

  /// The reply so far, or "" once `overflowed`.
  property string text: ""

  /// Set when the ceiling was passed. The reply is gone and will not be
  /// rebuilt: callers must not parse `text` while this is true.
  property bool overflowed: false

  /// Raised once per oversized reply.
  signal overflow(string label)

  function reset() {
    answer.text = ""
    answer.overflowed = false
  }

  splitMarker: ""

  property Connections watch: Connections {
    target: answer.process
    function onStarted() { answer.reset() }
  }

  onRead: function(chunk) {
    if (answer.overflowed) {
      return
    }
    if (answer.text.length + chunk.length <= answer.maxBytes) {
      answer.text += chunk
      return
    }
    answer.overflowed = true
    answer.text = ""
    console.warn("perfo: " + answer.label + " reply passed " + answer.maxBytes
                 + " bytes; rejecting the whole reply")
    answer.overflow(answer.label)
  }
}
