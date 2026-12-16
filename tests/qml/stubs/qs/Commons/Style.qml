pragma Singleton
import QtQuick
QtObject {
  readonly property int cornerRadius: 4
  readonly property QtObject font: QtObject {
    readonly property string family: "monospace"
    readonly property int caption: 10
    readonly property int bodySmall: 11
    readonly property int body: 12
    readonly property int subtitle: 14
    readonly property int title: 16
    readonly property int display: 22
  }
  function space(n) { return n * 4 }
}
