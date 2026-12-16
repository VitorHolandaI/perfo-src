import QtQuick

// The dash strip has the thermals in hand and never drew them: cpu_temp_c and
// the GPU devices are both collected by the Dashboard profile, so showing them
// costs no extra read. Disk temperature is deliberately absent from that
// profile, which is why it is not on this line.
Harness {
  id: test

  property var failures: []

  function expect(what, got, want) {
    if (got !== want) test.failures.push(what + ": veio '" + got + "', esperado '" + want + "'")
  }

  onReady: {
    var panel = test.panel

    test.setDetailSnapshot({
      fans: { fans: [{ label: "cpu_fan", rpm: 2100, chip: "coretemp" }] },
      // 47.6 and 51.2 round in opposite directions, so a truncating
      // implementation passes one and fails the other.
      cpu_temp_c: 47.6,
      gpu: { devices: [{ vendor: "Intel", usage_percent: 1, temperature_c: 44.1 },
                       { vendor: "Intel", usage_percent: 0, temperature_c: 51.2 }] }
    })

    test.expect("coolers detectados", panel.fans().length, 1)
    test.expect("temperatura da CPU", panel.dashCpuTempText, "CPU 48C")
    // The hottest device is the one that throttles, so the second one wins.
    test.expect("temperatura da GPU", panel.dashGpuTempText, "GPU 51C")

    // A machine with no thermal sensor must say so rather than show a zero.
    test.setDetailSnapshot({
      fans: { fans: [] },
      cpu_temp_c: null,
      gpu: { devices: [{ vendor: "Intel", usage_percent: 1, temperature_c: null }] }
    })

    test.expect("CPU sem sensor", panel.dashCpuTempText, "CPU --")
    // An iGPU with no hwmon never answers, so a permanent "GPU --" would be a
    // dead column. The field leaves the line instead.
    test.expect("GPU sem sensor sai da linha", panel.dashGpuTempText, "")

    // No GPU at all is the same case, and must not read as a missing sensor.
    test.setDetailSnapshot({ fans: { fans: [] }, cpu_temp_c: 40, gpu: { devices: [] } })
    test.expect("sem GPU nenhuma", panel.dashGpuTempText, "")
    test.expect("CPU segue desenhada", panel.dashCpuTempText, "CPU 40C")

    test.verdict("dash-temperatures", test.failures)
  }
}
