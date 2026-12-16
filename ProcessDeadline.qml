// Ends a helper that outlives its budget, and says so when it cannot.
//
// The replay helpers run one at a time behind a guard: `HistoryPage` sets
// `isFetchingWindow` before starting one and clears it in `onExited`. A helper
// that never exits therefore holds that guard for the life of the process, and
// the page stops updating without an error anywhere. The same shape wedged the
// NVIDIA sampler (src/data/nvidia_smi/mod.rs).
//
// Everything below follows the signal order quickshell 0.3.2 actually
// produces, measured rather than assumed:
//
//   - A run that works:   runningChanged(true), started, exited,
//                         runningChanged(false).
//   - A start that fails: one runningChanged(false) and nothing else. No
//                         `exited`, and no rising edge at all, which is why a
//                         deadline bound to `process.running` disarms itself
//                         instead of firing. A stop with no run behind it is
//                         therefore the failed start, and the only notice of
//                         it anyone gets.
//   - `running = false`:  asks for SIGTERM and nothing more. A child that
//                         ignores TERM keeps running, `running` stays true and
//                         `exited` never arrives. `Process` does expose
//                         `signal(int)`, so the escalation to SIGKILL happens
//                         here once TERM has had its grace period.
//
// Cases: tests/qml/tst_process_deadline.qml and
// tests/qml/tst_process_deadline_failed_start.qml.

import QtQuick

QtObject {
  id: deadline

  /// The helper to watch.
  required property var process

  /// A name for the log line, so a timeout says which helper gave up.
  property string label: "helper"

  /// Budget in milliseconds. Generous on purpose: this is a last resort for a
  /// wedged helper, not a latency target. A first replay of a large recording
  /// builds both sidecars before answering, which is seconds of honest work.
  property int budgetMs: 30000

  /// How long TERM, and then KILL, get to take effect before the next step.
  property int graceMs: 1500

  /// Raised once when the deadline, rather than the helper, ended the run.
  /// `reason` is "ended" (TERM was enough), "killed" (took a SIGKILL),
  /// "never-started" or "abandoned" (no exit ever arrived, so a caller holding
  /// a guard has to release it here or hold it forever).
  signal settled(string reason)

  /// Where the watched run is: idle, running, terminating, killing, ending
  /// (exit seen, waiting for the stop notification) or gone (given up on).
  property string phase: "idle"

  function finish(reason) {
    deadline.phase = "gone"
    deadline.termTimer.stop()
    deadline.killTimer.stop()
    deadline.reapTimer.stop()
    deadline.settled(reason)
  }

  property Connections watch: Connections {
    target: deadline.process

    function onRunningChanged() {
      if (deadline.process.running) {
        deadline.phase = "running"
        deadline.termTimer.restart()
        return
      }
      if (deadline.phase === "idle") {
        console.warn("perfo: " + deadline.label + " never started")
        deadline.finish("never-started")
        deadline.phase = "idle"
        return
      }
      deadline.phase = "idle"
      deadline.termTimer.stop()
      deadline.killTimer.stop()
      deadline.reapTimer.stop()
    }

    function onExited(exitCode, exitStatus) {
      var forced = deadline.phase === "terminating" ? "ended"
                 : (deadline.phase === "killing" ? "killed" : "")
      deadline.phase = "ending"
      deadline.termTimer.stop()
      deadline.killTimer.stop()
      deadline.reapTimer.stop()
      if (forced.length > 0) {
        deadline.settled(forced)
      }
    }
  }

  property Timer termTimer: Timer {
    interval: deadline.budgetMs
    repeat: false
    onTriggered: {
      if (deadline.phase !== "running") {
        return
      }
      console.warn("perfo: " + deadline.label + " exceeded " + deadline.budgetMs
                   + " ms and was ended")
      deadline.phase = "terminating"
      deadline.process.running = false
      deadline.killTimer.restart()
    }
  }

  property Timer killTimer: Timer {
    interval: deadline.graceMs
    repeat: false
    onTriggered: {
      if (deadline.phase !== "terminating") {
        return
      }
      console.warn("perfo: " + deadline.label + " ignored SIGTERM; sending SIGKILL")
      deadline.phase = "killing"
      deadline.process.signal(9)
      deadline.reapTimer.restart()
    }
  }

  property Timer reapTimer: Timer {
    interval: deadline.graceMs
    repeat: false
    onTriggered: {
      if (deadline.phase !== "killing") {
        return
      }
      console.warn("perfo: " + deadline.label + " survived SIGKILL; giving up on it")
      deadline.finish("abandoned")
    }
  }
}
