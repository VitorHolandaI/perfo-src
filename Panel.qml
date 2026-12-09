import QtQuick
import Quickshell
import qs.Commons
import qs.Ui

Panel {
  id: root
  moduleName: "vitor.perfo"
  ipcTarget: "vitor.perfo"
  manageIpc: false

  property var anchorItem: null
  property var hostWidget: null
  property var snapshot: hostWidget ? hostWidget.detailSnapshot : null
  property int page: 0
  readonly property var pageNames: ["DASH", "CPU", "IO", "NET", "MEM", "DISKS", "FANS", "GPU", "HIST", "HELP"]
  property var historyBuffer: []
  property int maxHistorySamples: 36000
  property bool historyRecording: true
  property var currentLiveSample: null
  property alias historyPageComp: historyPageComp

  /// The dash cooling line, as strings rather than only as drawn text: an id
  /// that nothing in this file reads is optimised away and cannot be reached
  /// from outside, so a test could not see what the strip shows.
  readonly property string dashCpuTempText: root.snapshot
    ? root.coolingLabel("CPU", root.snapshot.cpu_temp_c) : "CPU --"
  /// Empty when nothing on this machine answers with a GPU temperature. An
  /// iGPU with no hwmon under /sys/class/drm never will, so "GPU --" there is
  /// a column that is blank forever rather than a reading that is missing
  /// right now. The CPU field keeps its "--": coretemp is close to universal,
  /// so an absent reading there is news.
  readonly property string dashGpuTempText: {
    var hottest = root.snapshot ? root.hottestOf(root.gpus(), "temperature_c") : null
    return hottest === null ? "" : root.coolingLabel("GPU", hottest)
  }
  readonly property bool isSessionRecording: (typeof historyPageComp !== "undefined" && historyPageComp) ? historyPageComp.isSessionRecording : false

  // How many processes a saved recording carries per sample. Same knob and
  // same env var as the TUI's recording picker (src/tui/history/session.rs,
  // default_process_depth), so a widget recording and a TUI recording of the
  // same machine replay at the same depth. 0 means every process the
  // collector sends.
  readonly property int recordProcessDepth: {
    var override = parseInt(Quickshell.env("PERFO_RECORD_DEPTH"))
    return (!isNaN(override) && override >= 0) ? override : 30
  }
  // The live buffer stays shallow: it only feeds this panel's sparklines and
  // is kept for up to maxHistorySamples ticks.
  readonly property int liveProcessDepth: 8

  // A process merged in for its GPU or its sockets is outside the top-N
  // slice, so its start time has to come from the full snapshot. Mirrors
  // merge_gpu_processes / merge_socket_counters in src/tui/history/record.rs.
  function startTimeOf(pid) {
    var all = root.snapshot && root.snapshot.processes ? root.snapshot.processes : []
    for (var i = 0; i < all.length; i++) {
      if (all[i].pid === pid)
        return Number(all[i].start_time) || 0
    }
    return 0
  }

  onSnapshotChanged: root.recordHistorySample()

  onPageChanged: {
    if (root.page === 8 && historyPageComp) {
      historyPageComp.refreshRecordings()
    }
  }

  readonly property var barIdentity: hostWidget || root
  readonly property color foreground: bar ? bar.foreground : Color.foreground
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family
  // Mirrors BAD_LOSS_PCT in src/tui/cpu/format.rs: a bridge with no peer
  // piles up discards that mean nothing, so "any loss at all" is the wrong
  // alarm, and the TUI and the widget must not disagree about the threshold.
  readonly property real badLossPercent: 1.0
  readonly property int tableMountWidth: Style.space(220)
  readonly property int tableMetricWidth: Style.space(104)
  readonly property int metricLabelWidth: Style.space(72)
  readonly property int metricValueWidth: Style.space(110)

  function toggle() {
    if (root.opened) root.close()
    else root.open()
  }

  function open() {
    root.controller.show()
    if (historyPageComp) {
      historyPageComp.refreshRecordings()
    }
  }

  function close() {
    root.controller.hide()
  }

  // `bar.run` hands the string to `bash -lc`, and
  // omarchy-launch-floating-terminal-with-presentation then re-expands its
  // arguments inside a second `bash -c`. Both levels have to be quoted or a
  // space in $HOME splits the path in half.
  function shellQuote(value) {
    return "'" + String(value).replace(/'/g, "'\\''") + "'"
  }

  function openTerminal() {
    if (!root.bar) return
    root.close()
    // A bare `perfo` resolves through $PATH, which a plain `omarchy plugin add`
    // install never populates, so run the binary from the plugin tree instead.
    var binary = root.hostWidget && root.hostWidget.binaryPath
      ? root.shellQuote(root.shellQuote(root.hostWidget.binaryPath))
      : "perfo"
    root.bar.run("omarchy-launch-floating-terminal-with-presentation " + binary)
  }

  function movePage(delta) {
    root.page = (root.page + delta + root.pageNames.length) % root.pageNames.length
  }

  function toggleSessionsMenu() {
    if (historyPageComp) historyPageComp.showSessionsMenu = !historyPageComp.showSessionsMenu
  }

  function formatBytes(bytes) {
    var value = Number(bytes)
    if (!isFinite(value)) return "--"
    if (value >= 1073741824) return (value / 1073741824).toFixed(1) + "G"
    if (value >= 1048576) return (value / 1048576).toFixed(0) + "M"
    if (value >= 1024) return (value / 1024).toFixed(0) + "K"
    return Math.round(value) + "B"
  }

  function formatRate(bytes) {
    return formatBytes(bytes) + "/s"
  }

  function percent(value) {
    var number = Number(value)
    return isFinite(number) ? Math.max(0, Math.min(100, number)) : 0
  }

  function historyMax(values, floor) {
    var maximum = Number(floor) || 1
    if (!values) return maximum
    for (var index = 0; index < values.length; index++) maximum = Math.max(maximum, Number(values[index]) || 0)
    return maximum
  }

  // Guarded so a zero total never yields Infinity/NaN in a label or a width.
  readonly property real memPercent: (root.snapshot && root.snapshot.total_mem_bytes > 0)
    ? root.percent(root.snapshot.used_mem_bytes * 100 / root.snapshot.total_mem_bytes)
    : 0
  readonly property bool hasMemPercent: root.snapshot !== null && root.snapshot !== undefined
    && root.snapshot.total_mem_bytes > 0

  // Recomputed once per snapshot rather than once per sparkline bar.
  readonly property var ioHistory: root.snapshot ? root.busiestIoHistory() : { read: [], write: [] }

  // io_history is keyed by every /proc/diskstats device, in arbitrary order,
  // including virtual ones. Graph the busiest real device instead of whichever
  // key happens to come first.
  function busiestIoHistory() {
    if (!root.snapshot || !root.snapshot.io_history) return { read: [], write: [] }
    var keys = Object.keys(root.snapshot.io_history)
    var bestKey = ""
    var bestTotal = -1
    for (var index = 0; index < keys.length; index++) {
      var key = keys[index]
      if (/^(zram|loop|ram|sr|fd|dm-)/.test(key)) continue
      var candidate = root.snapshot.io_history[key]
      if (!candidate) continue
      var total = 0
      for (var series = 0; series < 2; series++) {
        var samples = candidate[series] || []
        for (var sample = 0; sample < samples.length; sample++) total += Number(samples[sample]) || 0
      }
      if (total > bestTotal) {
        bestTotal = total
        bestKey = key
      }
    }
    if (!bestKey) return { read: [], write: [] }
    var history = root.snapshot.io_history[bestKey]
    return { read: history[0] || [], write: history[1] || [] }
  }

  function allDisks() {
    return root.snapshot && root.snapshot.disks ? root.snapshot.disks : []
  }

  function disks() {
    return root.allDisks().slice(0, 5)
  }

  function interfaces() {
    return root.snapshot && root.snapshot.net && root.snapshot.net.ifaces
      ? root.snapshot.net.ifaces.slice(0, 5) : []
  }

  // Loss comes from the summary collector, never from the detail one. The
  // detail collector has `running: needsDetails`, so it is born when this
  // panel opens: its window would be the few seconds someone spends looking,
  // and would read 0% every time. The summary collector runs in the
  // background and answers what was lost while nobody was watching.
  function interfaceLoss(name) {
    var all = root.hostWidget && root.hostWidget.summarySnapshot
      ? root.hostWidget.summarySnapshot.net_loss : null
    if (!all) return null
    for (var i = 0; i < all.length; i++) {
      if (all[i].name === name) return all[i]
    }
    return null
  }

  // Interfaces that carried no packet at all are absent from net_loss: an
  // idle bridge discards every frame it is handed and is honestly at 100%,
  // which would be the only thing on screen.
  function lossLabel(name) {
    var entry = root.interfaceLoss(name)
    if (!entry) return "--"
    if (entry.lost === 0) return "0"
    return entry.lost + " / " + Number(entry.loss_pct).toFixed(1) + "%"
  }

  function lossColor(name) {
    var entry = root.interfaceLoss(name)
    if (!entry || entry.lost === 0) return root.foreground
    return entry.loss_pct >= root.badLossPercent ? Color.urgent : root.foreground
  }

  /// Whole degrees, or null when the machine has no such sensor. Never 0:
  /// zero degrees reads as a real cold measurement. Mirrors `temp_field` in
  /// src/recordings/timeline.rs.
  function wholeDegrees(raw) {
    if (raw === null || raw === undefined) return null
    var n = Number(raw)
    return isFinite(n) ? Math.round(n) : null
  }

  /// "CPU 48C", or "CPU --" when this machine exposes no sensor for it. A
  /// missing sensor is not 0 degrees, and drawing it as one would read as a
  /// cold machine rather than an unknown one.
  function coolingLabel(name, celsius) {
    var whole = root.wholeDegrees(celsius)
    return whole === null ? name + " --" : name + " " + whole + "C"
  }

  /// The hottest reading of a device list, which is the one that throttles.
  /// Mirrors `HistoryState::thermals` in src/tui/history/record.rs.
  function hottestOf(list, key) {
    if (!list || list.length === 0) return null
    var best = null
    for (var i = 0; i < list.length; i++) {
      var v = root.wholeDegrees(list[i][key])
      if (v !== null && (best === null || v > best)) best = v
    }
    return best
  }

  /// A fan always answers a number, so an empty list is the only way this
  /// machine can mean "no cooler"; a stopped fan is a real 0 RPM.
  function fastestFanRpm() {
    var all = root.fans()
    if (all.length === 0) return null
    var best = 0
    for (var i = 0; i < all.length; i++) {
      var rpm = Number(all[i].rpm) || 0
      if (rpm > best) best = rpm
    }
    return best
  }

  function perCoreDegrees() {
    var src = root.snapshot ? root.snapshot.per_core_temp_c : null
    if (!src) return []
    var out = []
    for (var i = 0; i < src.length; i++) out.push(root.wholeDegrees(src[i]))
    return out
  }

  function fans() {
    return root.snapshot && root.snapshot.fans && root.snapshot.fans.fans
      ? root.snapshot.fans.fans.slice(0, 6) : []
  }

  function gpus() {
    return root.snapshot && root.snapshot.gpu && root.snapshot.gpu.devices
      ? root.snapshot.gpu.devices : []
  }

  function npus() {
    return root.snapshot && root.snapshot.npu && root.snapshot.npu.devices
      ? root.snapshot.npu.devices : []
  }

  function processName(command, pid) {
    var executable = String(command || "").trim().split(/\s+/)[0]
    if (!executable) return String(pid)
    var slash = executable.lastIndexOf("/")
    if (slash >= 0) executable = executable.slice(slash + 1)
    executable = executable.replace(/^["']+|["']+$/g, "")
    return executable || String(pid)
  }

  function processSummary(processes) {
    if (!processes || processes.length === 0) return "none"
    var labels = []
    for (var index = 0; index < Math.min(4, processes.length); index++) {
      var process = processes[index]
      var name = root.processName(process.name || process.cmd, process.pid)
      labels.push(name + " " + Math.round(Number(process.cpu_percent) || 0) + "%")
    }
    return labels.join("   ")
  }

  function topProcesses(limit) {
    if (!root.snapshot || !root.snapshot.processes) return []
    return root.snapshot.processes.slice(0, limit)
  }

  function switchPage(direction) {
    movePage(direction)
  }

  KeyboardPanel {
    id: panel
    anchorItem: root.anchorItem
    owner: root.barIdentity
    bar: root.bar
    open: root.opened
    focusTarget: keyCatcher
    contentWidth: panel.fittedContentWidth(Style.space(540))
    contentHeight: panel.fittedContentHeight(content.implicitHeight)

    PanelKeyCatcher {
      id: keyCatcher
      anchors.fill: parent
      blocked: (typeof historyPageComp !== "undefined" && historyPageComp) ? historyPageComp.inputActiveFocus : false
      onMoveRequested: function(dx, dy) {
        if (dx !== 0) root.switchPage(dx)
      }
      onCloseRequested: {
        if (root.page === 8 && typeof historyPageComp !== "undefined" && historyPageComp) {
          if (historyPageComp.showRecordMenu) {
            historyPageComp.showRecordMenu = false
            return
          }
          if (historyPageComp.showSessionsMenu) {
            historyPageComp.showSessionsMenu = false
            return
          }
        }
        root.close()
      }
      onTextKey: function(text) {
        if (text === "?" || text === "/") {
          root.page = (root.page === 9 ? 0 : 9)
          return
        }
        if (root.page === 8 && typeof historyPageComp !== "undefined" && historyPageComp) {
          if (text === "," || text === "<") { historyPageComp.stepTimeline(-1); return }
          if (text === "." || text === ">") { historyPageComp.stepTimeline(1); return }
          if (text === "[" || text === "{") { historyPageComp.jumpTimeline(-1); return }
          if (text === "]" || text === "}") { historyPageComp.jumpTimeline(1); return }
          if (text === " ") { historyPageComp.togglePlayback(); return }
          if (text === "0") { historyPageComp.jumpToLive(); return }
          if (historyPageComp.showRecordMenu) {
            if (text === "1") { historyPageComp.toggleRecordSubsystem("cpu"); return }
            if (text === "2") { historyPageComp.toggleRecordSubsystem("mem"); return }
            if (text === "3") { historyPageComp.toggleRecordSubsystem("io"); return }
            if (text === "4") { historyPageComp.toggleRecordSubsystem("net"); return }
            if (text === "5") { historyPageComp.toggleRecordSubsystem("gpu"); return }
            if (text === "a" || text === "A") { historyPageComp.toggleAllRecordSubsystems(); return }
            if (text === "r" || text === "R" || text === "\r" || text === "\n") {
              historyPageComp.showRecordMenu = false
              historyPageComp.startSessionRecording()
              return
            }
          }
          if (text === "r" || text === "R") {
            if (historyPageComp.isSessionRecording) {
              historyPageComp.stopSessionRecording()
            } else {
              historyPageComp.showSessionsMenu = false
              historyPageComp.showRecordMenu = !historyPageComp.showRecordMenu
            }
            return
          }
          if (text === "s" || text === "S") {
            historyPageComp.showRecordMenu = false
            historyPageComp.showSessionsMenu = !historyPageComp.showSessionsMenu
            return
          }
        }
        if (text === "h" || text === "H") root.switchPage(-1)
        else if (text === "l" || text === "L") root.switchPage(1)
      }
    }

    Column {
      id: content
      width: parent.width
      spacing: Style.space(12)

      Row {
        width: parent.width
        height: Style.space(34)

        Column {
          width: parent.width - Style.space(118)
          anchors.verticalCenter: parent.verticalCenter
          PlainText { text: "PERFO"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.title; font.bold: true }
          PlainText { text: root.pageNames[root.page] + (root.page === 9 ? "" : " FOCUS"); color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
        }

        PlainText {
          width: Style.space(26)
          text: "<"
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.title
          horizontalAlignment: Text.AlignHCenter
          verticalAlignment: Text.AlignVCenter
          MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.switchPage(-1) }
        }

        PlainText {
          width: Style.space(26)
          text: ">"
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.title
          horizontalAlignment: Text.AlignHCenter
          verticalAlignment: Text.AlignVCenter
          MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.switchPage(1) }
        }

        PlainText {
          width: Style.space(26)
          text: "?"
          color: root.page === 9 ? Color.accent : root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.title
          font.bold: root.page === 9
          horizontalAlignment: Text.AlignHCenter
          verticalAlignment: Text.AlignVCenter
          MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.page = (root.page === 9 ? 0 : 9) }
        }

        PlainText {
          width: Style.space(34)
          text: (root.page + 1) + "/" + root.pageNames.length
          color: root.foreground
          opacity: 0.65
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          horizontalAlignment: Text.AlignRight
          verticalAlignment: Text.AlignVCenter
        }
      }

      Item {
        width: parent.width
        height: root.page === 8
          ? ((typeof historyPageComp !== "undefined" && historyPageComp && (historyPageComp.showSessionsMenu || historyPageComp.showRecordMenu)) ? Style.space(480) : Style.space(360))
          : (root.page === 7 && root.npus().length > 0 ? Style.space(320) : Style.space(260))
        clip: true

        Column {
          id: dashboardPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 0
          PlainText { text: "SYSTEM OVERVIEW"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           Row {
             width: parent.width
             spacing: Style.space(16)
             PlainText { width: root.metricValueWidth; text: root.snapshot ? "CPU " + Math.round(root.snapshot.overall_percent) + "%" : "CPU --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.hasMemPercent ? "MEM " + Math.round(root.memPercent) + "%" : "MEM --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? "LOAD " + Number(root.snapshot.load_avg[0]).toFixed(2) : "LOAD --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
          }
          Rectangle {
            width: parent.width
            height: Style.space(42)
            color: "transparent"
            border.color: root.foreground
            border.width: 1
            Row {
              anchors.fill: parent
              anchors.margins: 4
              spacing: 1
              Repeater {
                id: dashboardHistoryRepeater
                model: root.snapshot ? root.snapshot.cpu_history : []
                delegate: Rectangle { width: Math.max(1, (parent.width / Math.max(1, dashboardHistoryRepeater.count)) - 1); height: Math.max(2, parent.height * root.percent(modelData) / 100); anchors.bottom: parent.bottom; color: Color.accent }
              }
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.page = 8
            }
          }
           Row {
             width: parent.width
             spacing: Style.space(12)
             PlainText { width: root.metricValueWidth * 2; text: root.snapshot ? "NET " + root.formatRate(root.snapshot.net.totals.rx_bps) + " / " + root.formatRate(root.snapshot.net.totals.tx_bps) : "NET --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: root.metricValueWidth * 2; text: root.snapshot ? "IO " + root.formatRate(root.totalRead()) + " / " + root.formatRate(root.totalWrite()) : "IO --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
          }
           PlainText { text: root.snapshot && root.disks().length > 0 ? "DISK " + root.disks()[0].mount + " " + Number(root.disks()[0].percent).toFixed(0) + "%" : "DISK --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
           // Both readings are already collected by the Dashboard profile, so
           // drawing them here costs no extra hwmon read. Disk temperature is
           // left out on purpose: that profile does not collect it.
           Row {
             width: parent.width
             spacing: Style.space(12)
             PlainText { width: root.metricValueWidth; text: root.snapshot ? "FANS " + root.fans().length : "FANS --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: root.metricValueWidth; text: root.dashCpuTempText; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             // A Row skips an invisible child entirely, spacing included, so
             // the cooler and CPU fields keep their columns.
             PlainText { visible: root.dashGpuTempText.length > 0; width: root.metricValueWidth; text: root.dashGpuTempText; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
          }
           PlainText { text: root.gpus().length > 0 ? "GPU " + root.gpus()[0].vendor + " " + (root.gpus()[0].usage_percent === null ? "--" : Number(root.gpus()[0].usage_percent).toFixed(0) + "%") : "GPU --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
           PlainText { text: "TOP PROCESSES"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           ProcessGrid {
             id: dashboardProcessGrid
             width: parent.width
             processes: root.topProcesses(4)
             foreground: root.foreground
             fontFamily: root.fontFamily
             columnSpacing: Style.space(16)
             rowSpacing: Style.space(3)
           }
        }

        Column {
          id: cpuPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 1
          PlainText { text: "CPU HISTORY"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          Rectangle {
            width: parent.width
            height: Style.space(72)
            color: "transparent"
            border.color: root.foreground
            border.width: 1
            Row {
              anchors.fill: parent
              anchors.margins: 4
              spacing: 1
              Repeater {
                id: cpuHistoryRepeater
                model: root.snapshot ? root.snapshot.cpu_history : []
                delegate: Rectangle { width: Math.max(1, (parent.width / Math.max(1, cpuHistoryRepeater.count)) - 1); height: Math.max(2, parent.height * root.percent(modelData) / 100); anchors.bottom: parent.bottom; color: Color.accent }
              }
            }
          }
          PlainText { text: "PER-CORE"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          Row {
            width: parent.width
            height: Style.space(28)
            spacing: 2
            Repeater {
              id: coreRepeater
              model: root.snapshot ? root.snapshot.per_core : []
              delegate: Rectangle { width: Math.max(2, (parent.width / Math.max(1, coreRepeater.count)) - 2); height: Math.max(2, parent.height * root.percent(modelData) / 100); anchors.bottom: parent.bottom; color: Color.accent }
            }
          }
           Row {
             width: parent.width
             spacing: Style.space(16)
             PlainText { width: root.metricValueWidth; text: root.snapshot ? "LOAD " + Number(root.snapshot.load_avg[0]).toFixed(2) : "LOAD --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? "IOWAIT " + Number(root.snapshot.iowait_percent).toFixed(1) + "%" : "IOWAIT --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
             PlainText { width: root.metricValueWidth; text: root.snapshot && root.snapshot.cpu_temp_c !== null ? "TEMP " + Number(root.snapshot.cpu_temp_c).toFixed(0) + "C" : "TEMP --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
          }
           PlainText { text: "TOP PROCESSES"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           ProcessGrid {
             width: parent.width
             processes: root.topProcesses(8)
             foreground: root.foreground
             fontFamily: root.fontFamily
             columnSpacing: Style.space(16)
             rowSpacing: Style.space(3)
           }
        }

        Column {
          id: ioPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 2
          PlainText { text: "DISK ACTIVITY"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           Row {
             width: parent.width
             PlainText { width: root.metricLabelWidth; text: "READ"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatRate(root.totalRead()) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricLabelWidth; text: "WRITE"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatRate(root.totalWrite()) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
           }
           Row {
             width: parent.width
             PlainText { width: root.metricLabelWidth; text: "PRESSURE"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? Number(root.snapshot.io_pressure_some[0]).toFixed(2) : "--"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: Style.space(18); text: "/"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? Number(root.snapshot.io_pressure_some[1]).toFixed(2) : "--"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: Style.space(18); text: "/"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? Number(root.snapshot.io_pressure_some[2]).toFixed(2) : "--"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
           }
          Rectangle {
            width: parent.width
            height: Style.space(56)
            color: "transparent"
            border.color: root.foreground
            border.width: 1
            Row {
              anchors.fill: parent
              anchors.margins: 4
              spacing: 1
              Repeater {
                id: ioHistoryRepeater
                model: root.ioHistory.read
                delegate: Rectangle { width: Math.max(1, (parent.width / Math.max(1, ioHistoryRepeater.count)) - 1); height: Math.max(2, parent.height * Number(modelData) / root.historyMax(root.ioHistory.read, 1)); anchors.bottom: parent.bottom; color: Color.accent }
              }
            }
          }
           Repeater {
             model: root.disks()
             delegate: Row {
               width: ioPage.width
               PlainText { width: root.tableMountWidth; text: modelData.mount; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; elide: Text.ElideRight }
               PlainText { width: root.tableMetricWidth; text: "R " + root.formatRate(modelData.read_bps); color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
               PlainText { width: root.tableMetricWidth; text: "W " + root.formatRate(modelData.write_bps); color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             }
          }
        }

        Column {
          id: netPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 3
          PlainText { text: "NETWORK HISTORY"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           Row {
             width: parent.width
             spacing: Style.space(14)
             PlainText { width: root.metricLabelWidth; text: "RX"; color: Color.accent; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; font.bold: true }
             PlainText { width: root.metricLabelWidth; text: "TX"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; font.bold: true }
          }
          Rectangle {
            width: parent.width
            height: Style.space(72)
            color: "transparent"
            border.color: root.foreground
            border.width: 1
            Column {
              anchors.fill: parent
              anchors.margins: 4
              spacing: 2
              Row {
                width: parent.width
                height: (parent.height - 2) / 2
                spacing: 1
                Repeater {
                  id: rxHistoryRepeater
                  model: root.snapshot ? root.snapshot.net.rx_history : []
                  delegate: Rectangle { width: Math.max(1, (parent.width / Math.max(1, rxHistoryRepeater.count)) - 1); height: Math.max(2, parent.height * Number(modelData) / root.historyMax(root.snapshot.net.rx_history, 1)); anchors.bottom: parent.bottom; color: Color.accent }
                }
              }
              Row {
                width: parent.width
                height: (parent.height - 2) / 2
                spacing: 1
                Repeater {
                  id: txHistoryRepeater
                  model: root.snapshot ? root.snapshot.net.tx_history : []
                  delegate: Rectangle { width: Math.max(1, (parent.width / Math.max(1, txHistoryRepeater.count)) - 1); height: Math.max(2, parent.height * Number(modelData) / root.historyMax(root.snapshot.net.tx_history, 1)); anchors.bottom: parent.bottom; color: root.foreground }
                }
              }
            }
          }
           Row {
             width: parent.width
             PlainText { width: root.metricLabelWidth; text: "RX"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatRate(root.snapshot.net.totals.rx_bps) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricLabelWidth; text: "TX"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatRate(root.snapshot.net.totals.tx_bps) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
           }
          PlainText { text: "INTERFACES / LOST SINCE THIS PANEL WAS LAST CLOSED"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
           Repeater {
             model: root.interfaces()
             delegate: Row {
               width: netPage.width
               PlainText { width: root.tableMountWidth; text: modelData.name; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; elide: Text.ElideRight }
               PlainText { width: root.tableMetricWidth; text: "RX " + root.formatRate(modelData.rx_bps); color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
               PlainText { width: root.tableMetricWidth; text: "TX " + root.formatRate(modelData.tx_bps); color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
               PlainText { width: root.tableMetricWidth; text: root.lossLabel(modelData.name); color: root.lossColor(modelData.name); font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
             }
           }
        }

        Column {
          id: memPage
          anchors.fill: parent
          spacing: Style.space(10)
          visible: root.page === 4
          PlainText { text: "MEMORY"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          PlainText { text: root.hasMemPercent ? Math.round(root.memPercent) + "% USED" : "-- USED"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.display; font.bold: true }
          Rectangle { width: parent.width; height: Style.space(14); color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.15); Rectangle { width: parent.width * root.memPercent / 100; height: parent.height; color: Color.accent } }
           Row {
             width: parent.width
             PlainText { width: root.metricLabelWidth; text: "USED"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatBytes(root.snapshot.used_mem_bytes) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
             PlainText { width: root.metricLabelWidth + Style.space(22); text: "AVAILABLE"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
             PlainText { width: root.metricValueWidth; text: root.snapshot ? root.formatBytes(root.snapshot.mem.available) : "--"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.body }
           }
          PlainText { text: root.snapshot ? "SWAP " + root.formatBytes(root.snapshot.mem.swap_used) + " / " + root.formatBytes(root.snapshot.mem.swap_total) : "SWAP --"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
          PlainText { text: root.snapshot ? "PRESSURE " + Number(root.snapshot.mem.psi_some_10).toFixed(2) + " / " + Number(root.snapshot.mem.psi_some_60).toFixed(2) + " / " + Number(root.snapshot.mem.psi_some_300).toFixed(2) : "PRESSURE --"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
        }

        Column {
          id: diskPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 5
          PlainText { text: "FILESYSTEMS"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          Repeater {
            model: root.disks()
            delegate: Item {
              width: diskPage.width
              height: Style.space(34)
              PlainText { width: Style.space(92); text: modelData.mount; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight }
              Rectangle { x: Style.space(96); y: Style.space(7); width: parent.width - Style.space(150); height: Style.space(10); color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.15); Rectangle { width: parent.width * root.percent(modelData.percent) / 100; height: parent.height; color: modelData.percent >= 90 ? Color.urgent : Color.accent } }
              PlainText { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: Number(modelData.percent).toFixed(0) + "%"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
            }
          }
        }

        Column {
          id: fanPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 6
          PlainText { text: "COOLING / FANS"; color: root.foreground; opacity: 0.65; font.family: root.fontFamily; font.pixelSize: Style.font.caption }
          PlainText { text: root.snapshot && root.snapshot.cpu_temp_c !== null ? "CPU " + Number(root.snapshot.cpu_temp_c).toFixed(0) + "C" : "CPU TEMP --"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.subtitle; font.bold: true }
          PlainText { text: root.fans().length > 0 ? "EVERY DETECTED COOLER" : "NO READABLE COOLERS"; color: root.foreground; opacity: 0.7; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
          Repeater {
            model: root.fans()
            delegate: Row {
              width: fanPage.width
              height: Style.space(22)
              PlainText { width: root.tableMountWidth; text: modelData.label; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; elide: Text.ElideRight; anchors.verticalCenter: parent.verticalCenter }
              PlainText { width: root.tableMetricWidth; text: modelData.rpm + " RPM"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; anchors.verticalCenter: parent.verticalCenter }
              PlainText { width: root.tableMetricWidth; text: "[" + modelData.chip + "]"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; elide: Text.ElideRight; anchors.verticalCenter: parent.verticalCenter }
            }
          }
        }

        Column {
          anchors.fill: parent
          visible: root.page === 7
          GpuPage {
            width: parent.width
            devices: root.gpus()
            npuDevices: root.npus()
            processes: root.snapshot && root.snapshot.processes ? root.snapshot.processes : []
            totalMemoryBytes: root.snapshot ? root.snapshot.total_mem_bytes : 0
            foreground: root.foreground
            fontFamily: root.fontFamily
          }
        }

        Column {
          anchors.fill: parent
          visible: root.page === 8
          HistoryPage {
            id: historyPageComp
            width: parent.width
            visible: parent.visible
            history: root.historyBuffer
            liveSample: root.currentLiveSample
            foreground: root.foreground
            fontFamily: root.fontFamily
            isRecording: root.historyRecording
            onToggleRecordingRequested: root.historyRecording = !root.historyRecording
            onRequestCapacity: function(samples) { root.ensureHistoryCapacity(samples) }
          }
        }

        Column {
          id: helpPage
          anchors.fill: parent
          spacing: Style.space(8)
          visible: root.page === 9

          PlainText {
            text: "PERFO HELP & SHORTCUTS"
            color: root.foreground
            opacity: 0.65
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }

          Row {
            width: parent.width
            spacing: Style.space(16)

            Column {
              width: (parent.width - Style.space(16)) / 2
              spacing: Style.space(4)

              PlainText {
                text: "PANEL & WIDGET"
                color: Color.accent
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                font.bold: true
              }
              PlainText { text: "< / > or h / l: Switch pages"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "? or F1: Open this help panel"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "Left-click bar: Toggle panel"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "Right-click bar: Open TUI"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "Esc: Close popup panel"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }

              Item { width: 1; height: Style.space(4) }

              PlainText {
                text: "TERMINAL TUI"
                color: Color.accent
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                font.bold: true
              }
              PlainText { text: "1 - 7: Fullscreen pane / return"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "m: Menu / ? or h: Help modal"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "y or Enter: Copy command"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "<- ->: Scroll proc command"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
            }

            Column {
              width: (parent.width - Style.space(16)) / 2
              spacing: Style.space(4)

              PlainText {
                text: "HIST PAGE (REPLAY)"
                color: Color.accent
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
                font.bold: true
              }
              PlainText { text: "Space: Play / Pause replay"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: ", / . or < / >: Step 1s back/fwd"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "[ / ]: Jump 10s back/fwd"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "0: Jump to LIVE (now)"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "r: Toggle flight recording"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "s: Saved sessions menu"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "Zoom: 1m to 10h spans"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
              PlainText { text: "Report: Export txt analysis"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall }
            }
          }
        }
      }

      Rectangle {
        width: parent.width
        height: Style.space(38)
        color: "transparent"
        border.color: root.foreground
        border.width: 1
        radius: Style.cornerRadius
        PlainText { anchors.fill: parent; text: "OPEN FULL TUI"; color: root.foreground; font.family: root.fontFamily; font.pixelSize: Style.font.bodySmall; font.bold: true; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        MouseArea { anchors.fill: parent; onClicked: root.openTerminal() }
      }
    }
  }

  // read_bps/write_bps are per block device, while `disks` is per mount, so
  // several mounts on one device (btrfs subvolumes, bind mounts) repeat the
  // same rate. Count each device once, and use the untruncated list so a
  // filesystem past the fifth still contributes.
  function totalDeviceRate(field) {
    var total = 0
    var seen = ({})
    var list = root.allDisks()
    for (var index = 0; index < list.length; index++) {
      var entry = list[index]
      var device = String(entry.name || entry.mount || index)
      if (seen[device]) continue
      seen[device] = true
      total += Number(entry[field]) || 0
    }
    return total
  }

  function totalRead() {
    return root.totalDeviceRate("read_bps")
  }

  function totalWrite() {
    return root.totalDeviceRate("write_bps")
  }

  function sampleFromSnapshot() {
    if (!root.snapshot) return null
    var now = new Date()
    var timeStr = ("0" + now.getHours()).slice(-2) + ":" +
                  ("0" + now.getMinutes()).slice(-2) + ":" +
                  ("0" + now.getSeconds()).slice(-2)

    var memPct = (root.snapshot.total_mem_bytes > 0)
      ? root.percent(root.snapshot.used_mem_bytes * 100 / root.snapshot.total_mem_bytes)
      : 0

    var gpuPct = 0
    var gpuProcs = []
    if (root.snapshot.gpu && root.snapshot.gpu.devices && root.snapshot.gpu.devices.length > 0) {
      if (root.snapshot.gpu.devices[0].usage_percent !== null) {
        gpuPct = Number(root.snapshot.gpu.devices[0].usage_percent) || 0
      }
      for (var d = 0; d < root.snapshot.gpu.devices.length; d++) {
        var dev = root.snapshot.gpu.devices[d]
        if (dev.processes) {
          for (var gp = 0; gp < dev.processes.length; gp++) {
            var g = dev.processes[gp]
            gpuProcs.push({
              pid: g.pid,
              gpu_percent: Number(g.gpu_percent) || 0,
              vram_bytes: Number(g.memory_used_bytes) || 0
            })
          }
        }
      }
    }

    var netRx = (root.snapshot.net && root.snapshot.net.totals) ? (Number(root.snapshot.net.totals.rx_bps) || 0) : 0
    var netTx = (root.snapshot.net && root.snapshot.net.totals) ? (Number(root.snapshot.net.totals.tx_bps) || 0) : 0
    var netRate = netRx + netTx

    var netProcs = []
    if (root.snapshot.net && root.snapshot.net.proc_net) {
      for (var np = 0; np < root.snapshot.net.proc_net.length; np++) {
        var npItem = root.snapshot.net.proc_net[np]
        netProcs.push({
          pid: npItem.pid,
          tcp_est: Number(npItem.tcp_est) || 0,
          tcp_listen: Number(npItem.tcp_listen) || 0,
          udp: Number(npItem.udp) || 0,
          total_sockets: (Number(npItem.tcp_est) || 0) + (Number(npItem.tcp_listen) || 0) + (Number(npItem.udp) || 0),
          rx_bytes: Number(npItem.rx_bytes) || 0,
          tx_bytes: Number(npItem.tx_bytes) || 0,
          rx_bps: Number(npItem.rx_bps) || 0,
          tx_bps: Number(npItem.tx_bps) || 0
        })
      }
    }

    var readRate = root.totalRead()
    var writeRate = root.totalWrite()
    var ioMb = (readRate + writeRate) / 1048576

    var procs = []
    if (root.snapshot.processes) {
      var raw = root.snapshot.processes
      // A saved recording has to carry the same process depth the TUI's own
      // recorder writes, or replaying a widget recording in the TUI shows a
      // table 8 rows deep and looks broken.
      var procLimit = root.isSessionRecording ? root.recordProcessDepth : root.liveProcessDepth
      if (procLimit === 0)
        procLimit = raw.length
      for (var i = 0; i < Math.min(raw.length, procLimit); i++) {
        var p = raw[i]
        var gpuMatch = null
        for (var gi = 0; gi < gpuProcs.length; gi++) {
          if (gpuProcs[gi].pid === p.pid) {
            gpuMatch = gpuProcs[gi]
            break
          }
        }
        var netMatch = null
        for (var ni = 0; ni < netProcs.length; ni++) {
          if (netProcs[ni].pid === p.pid) {
            netMatch = netProcs[ni]
            break
          }
        }
        var cmdStr = String(p.cmd || "")
        if (cmdStr.length > 160) cmdStr = cmdStr.substring(0, 159) + "…"
        procs.push({
          pid: p.pid,
          // A pid alone does not identify a process across time; the TUI's
          // replay pairs it with the start time to tell "still running" from
          // "pid reused". See src/tui/history/traceable.rs.
          start_time: Number(p.start_time) || 0,
          name: p.name || "",
          cmd: cmdStr,
          cpu_percent: Number(p.cpu_percent) || 0,
          mem_bytes: Number(p.mem_bytes) || 0,
          user: p.user || "",
          read_bps: Number(p.read_bps) || 0,
          write_bps: Number(p.write_bps) || 0,
          gpu_percent: gpuMatch ? gpuMatch.gpu_percent : 0,
          vram_bytes: gpuMatch ? gpuMatch.vram_bytes : 0,
          tcp_est: netMatch ? netMatch.tcp_est : 0,
          tcp_listen: netMatch ? netMatch.tcp_listen : 0,
          udp: netMatch ? netMatch.udp : 0,
          total_sockets: netMatch ? netMatch.total_sockets : 0,
          net_rx_bps: netMatch ? netMatch.rx_bps : 0,
          net_tx_bps: netMatch ? netMatch.tx_bps : 0,
          net_rx_bytes: netMatch ? netMatch.rx_bytes : 0,
          net_tx_bytes: netMatch ? netMatch.tx_bytes : 0
        })
      }
    }

    for (var g2 = 0; g2 < gpuProcs.length; g2++) {
      var gpItem = gpuProcs[g2]
      var alreadyIn = false
      for (var pi = 0; pi < procs.length; pi++) {
        if (procs[pi].pid === gpItem.pid) {
          alreadyIn = true
          break
        }
      }
      if (!alreadyIn) {
        procs.push({
          pid: gpItem.pid,
          start_time: root.startTimeOf(gpItem.pid),
          name: "",
          cmd: "",
          cpu_percent: 0,
          mem_bytes: 0,
          user: "",
          read_bps: 0,
          write_bps: 0,
          gpu_percent: gpItem.gpu_percent,
          vram_bytes: gpItem.vram_bytes,
          tcp_est: 0,
          tcp_listen: 0,
          udp: 0,
          total_sockets: 0,
          net_rx_bps: 0,
          net_tx_bps: 0,
          net_rx_bytes: 0,
          net_tx_bytes: 0
        })
      }
    }

    for (var n2 = 0; n2 < netProcs.length; n2++) {
      var npSock = netProcs[n2]
      var netAlreadyIn = false
      for (var pi2 = 0; pi2 < procs.length; pi2++) {
        if (procs[pi2].pid === npSock.pid) {
          netAlreadyIn = true
          break
        }
      }
      if (!netAlreadyIn) {
        var matchedCmd = ""
        if (root.snapshot.processes) {
          for (var prIdx = 0; prIdx < root.snapshot.processes.length; prIdx++) {
            if (root.snapshot.processes[prIdx].pid === npSock.pid) {
              matchedCmd = root.snapshot.processes[prIdx].cmd || root.snapshot.processes[prIdx].name || ""
              break
            }
          }
        }
        procs.push({
          pid: npSock.pid,
          start_time: root.startTimeOf(npSock.pid),
          name: matchedCmd,
          cmd: matchedCmd,
          cpu_percent: 0,
          mem_bytes: 0,
          user: "",
          read_bps: 0,
          write_bps: 0,
          gpu_percent: 0,
          vram_bytes: 0,
          tcp_est: npSock.tcp_est,
          tcp_listen: npSock.tcp_listen,
          udp: npSock.udp,
          total_sockets: npSock.total_sockets,
          net_rx_bps: npSock.rx_bps,
          net_tx_bps: npSock.tx_bps,
          net_rx_bytes: npSock.rx_bytes,
          net_tx_bytes: npSock.tx_bytes
        })
      }
    }

    return {
      timestamp: timeStr,
      cpu: Math.round(Number(root.snapshot.overall_percent) || 0),
      mem: Math.round(memPct),
      io_mb: ioMb,
      gpu: Math.round(gpuPct),
      read_bps: readRate,
      write_bps: writeRate,
      net_rx_bps: netRx,
      net_tx_bps: netTx,
      net_rate: netRate,
      cpu_temp_c: root.wholeDegrees(root.snapshot.cpu_temp_c),
      gpu_temp_c: root.hottestOf(root.snapshot.gpu ? root.snapshot.gpu.devices : null, "temperature_c"),
      disk_temp_c: root.hottestOf(root.snapshot.disks, "temp_c"),
      fan_rpm: root.fastestFanRpm(),
      per_core_temp_c: root.perCoreDegrees(),
      processes: procs
    }
  }

  function recordHistorySample() {
    var sample = root.sampleFromSnapshot()
    if (!sample) return
    if (root.historyRecording) {
      var buf = root.historyBuffer
      buf.push(sample)
      if (buf.length > root.maxHistorySamples + 50) {
        buf = buf.slice(buf.length - root.maxHistorySamples)
      }
      root.historyBuffer = buf
    }
    // liveSample changes after the in-place append so HistoryPage rebuilds
    // against the latest buffer without copying the full history every tick.
    root.currentLiveSample = sample
  }

  function ensureHistoryCapacity(needed) {
    var minCapacity = Math.max(3600, Math.min(604800, Number(needed) || 36000))
    if (minCapacity > root.maxHistorySamples) {
      root.maxHistorySamples = minCapacity
    }
  }
}
