import QtQuick
Item {
  id: panelStub
  property string moduleName: ""
  property string ipcTarget: ""
  property bool manageIpc: true
  property var bar: null
  property var anchorItem: null
  property bool opened: false
  property QtObject controller: QtObject {
    function show() { panelStub.opened = true }
    function hide() { panelStub.opened = false }
  }
  function fittedContentWidth(w) { return w }
  function fittedContentHeight(h) { return h }
}
