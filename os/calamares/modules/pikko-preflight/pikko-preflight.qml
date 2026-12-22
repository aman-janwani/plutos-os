// pikko-preflight: shows what `pikko-install check --json` found. One screen per refusal id (title, body,
// primary action); several at once show the first and say how many more there are. Data comes
// from prep.js, written by prep.py before Calamares starts (QML cannot run programs).
// A view cannot switch Calamares's Next off (spike B), so a computer that cannot be installed
// on gets a shorter sequence (settings-stop.conf: welcome, this screen, choices with only Try).
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.calamares.core 1.0
import "file:///run/pikko-installer/prep.js" as Prep
import "palette.js" as P

Item {
    id: root
    readonly property var blocking: Prep.data.blocking
    readonly property var current: blocking.length > 0 ? blocking[0] : null
    readonly property var w: Prep.data.words.preflight

    function closeInstaller() {
        try { ViewManager.quit() } catch (e) { console.log("PIKKO quit unavailable: " + e) }
    }

    // As drawn (KB board InstDisk): a title, plain words under it, and the one blue button.
    Rectangle { anchors.fill: parent; color: P.page }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Text {
            id: title
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            color: P.ink
            font { family: P.font_heading; pixelSize: 28; weight: Font.DemiBold }
            lineHeight: 1.2
            text: root.current ? root.current.title : root.w.ok_title
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Text {
            id: body
            Layout.fillWidth: true
            Layout.topMargin: 8
            wrapMode: Text.WordWrap
            color: P.quiet
            font { family: P.font_body; pixelSize: 16 }
            lineHeight: 1.25
            text: root.current ? root.current.body : root.w.ok_body
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        RowLayout {
            visible: root.blocking.length > 1
            Layout.fillWidth: true
            Layout.topMargin: 18
            spacing: 9
            // a red dot beside the words (on white, red is never the words' colour)
            Rectangle { Layout.alignment: Qt.AlignTop; Layout.topMargin: 7; width: 7; height: 7; radius: 3.5; color: P.needs_you }
            Text {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: P.ink
                font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
                text: root.w.more.replace("{n}", root.blocking.length - 1)
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
        Button {
            id: actionBtn
            visible: root.current !== null
            Layout.topMargin: 24
            text: root.current ? root.current.action : ""
            Accessible.name: text
            onClicked: root.closeInstaller()
            leftPadding: 18; rightPadding: 18
            implicitHeight: 44
            contentItem: Text { text: actionBtn.text; color: P.on_brand; font { family: P.font_body; pixelSize: 14; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
            background: Rectangle { color: P.brand; radius: 9 }
        }
        Item { Layout.fillHeight: true }
    }
    function onActivate() {
        console.log("PIKKO preflight screen=" + (root.current ? root.current.id : "ok"))
    }
}
