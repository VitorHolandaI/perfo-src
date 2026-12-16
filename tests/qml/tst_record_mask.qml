import QtQuick

// "Select all" in the record picker must cycle ALL -> one subsystem -> ALL.
// The bug this protects against: the on-branch of toggleAllRecordSubsystems()
// forgot recordTemp, so TEMP could never be re-enabled and the third press did
// nothing at all.
Harness {
  id: test

  property var failures: []

  function countOn() {
    var page = test.page
    var flags = [page.recordCpu, page.recordMem, page.recordIo,
                 page.recordNet, page.recordGpu, page.recordTemp]
    var on = 0
    for (var i = 0; i < flags.length; i++) if (flags[i]) on++
    return on
  }

  onReady: {
    var page = test.page

    if (test.countOn() !== 6) test.failures.push("estado inicial nao e ALL")

    page.toggleAllRecordSubsystems()
    if (test.countOn() === 0) test.failures.push("1o toque desligou todos os subsistemas")
    if (!page.recordCpu) test.failures.push("1o toque deveria manter CPU ligada")

    page.toggleAllRecordSubsystems()
    if (!page.recordTemp) test.failures.push("2o toque nao religou TEMP")
    if (test.countOn() !== 6) test.failures.push("2o toque nao voltou para ALL")

    page.toggleAllRecordSubsystems()
    if (test.countOn() !== 1 || !page.recordCpu) {
      test.failures.push("3o toque nao repetiu o ciclo")
    }

    test.verdict("record-mask", test.failures)
  }
}
