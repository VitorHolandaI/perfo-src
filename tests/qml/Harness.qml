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

  // One verdict per case. run.sh owns the exit code, so this only has to be
  // greppable and to carry why it failed.
  function verdict(caseName, failures) {
    if (failures.length === 0) {
      console.log("RESULT PASS " + caseName)
      return
    }
    console.warn("RESULT FAIL " + caseName + " :: " + failures.join(" | "))
  }
}
