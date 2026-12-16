import QtQuick

// The one verdict line a case prints. run.sh owns the exit code, so this only
// has to be greppable and to carry why it failed.
QtObject {
  function report(caseName, failures) {
    if (failures.length === 0) {
      console.log("RESULT PASS " + caseName)
      return
    }
    console.warn("RESULT FAIL " + caseName + " :: " + failures.join(" | "))
  }
}
