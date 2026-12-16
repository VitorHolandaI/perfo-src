import QtQuick
Item {
  id: kb
  property var anchorItem: null
  property var owner: null
  property var bar: null
  property bool open: false
  property var focusTarget: null
  property real contentWidth: 0
  property real contentHeight: 0
  function fittedContentWidth(w) { return w }
  function fittedContentHeight(h) { return h }
}
