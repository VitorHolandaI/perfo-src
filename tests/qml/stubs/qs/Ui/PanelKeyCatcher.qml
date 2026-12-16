import QtQuick
Item {
  property bool blocked: false
  signal moveRequested(int dx, int dy)
  signal closeRequested()
  signal textKey(string text)
}
