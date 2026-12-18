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

    Rectangle { anchors.fill: parent; color: P.night }
    ColumnLayout {
        anchors { fill: parent; margins: 40 }
        spacing: 18
        Text {
            id: title
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            color: P.mist
            font { family: P.font_heading; pixelSize: 30; weight: Font.DemiBold }
            text: root.current ? root.current.title : root.w.ok_title
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Text {
            id: body
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            color: P.muted
            font { family: P.font_body; pixelSize: 18 }
            lineHeight: 1.25
            text: root.current ? root.current.body : root.w.ok_body
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Text {
            visible: root.blocking.length > 1
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            color: P.warn
            font { family: P.font_body; pixelSize: 16 }
            text: root.w.more.replace("{n}", root.blocking.length - 1)
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
        Button {
            visible: root.current !== null
            text: root.current ? root.current.action : ""
            Accessible.name: text
            onClicked: root.closeInstaller()
            contentItem: Text { text: parent.text; color: P.on_brand; font { family: P.font_body; pixelSize: 18; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
            background: Rectangle { color: P.brand; radius: 10 }
            padding: 14
        }
        Item { Layout.fillHeight: true }
    }
    function onActivate() {
        console.log("PIKKO preflight screen=" + (root.current ? root.current.id : "ok"))
    }
}
