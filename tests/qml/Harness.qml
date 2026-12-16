import QtQuick
import Quickshell

// Loads the real Panel.qml from PERFO_ROOT and hands its HistoryPage to the case.
// qs.Commons and qs.Ui come from ./stubs because this runs without the Omarchy
// shell; everything the cases assert on is the plugin's own code.
ShellRoot {
  id: harness

  property var panel: loader.item
  property var page: panel ? panel.historyPageComp : null

  signal ready()

  /// Feeds the panel the snapshot it would get from the shell. Cases that
  /// assert on what a page draws need to choose the numbers it draws from.
  function setDetailSnapshot(snapshot) {
    host.detailSnapshot = snapshot
  }

  QtObject {
    id: host
    property var snapshot: null
    property var detailSnapshot: null
    property var summarySnapshot: null
  }

  Loader {
    id: loader
    source: "file://" + (Quickshell.env("PERFO_ROOT") || "") + "/Panel.qml"
    onLoaded: {
      item.hostWidget = host
      harness.ready()
    }
  }

  Verdict { id: judge }

  function verdict(caseName, failures) {
    judge.report(caseName, failures)
  }
}
