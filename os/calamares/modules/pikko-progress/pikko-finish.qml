// The last page, after the job: what to do next. Closing the window restarts the computer (the
// pikko-installer launcher does that once the install finished, with a fixed command).
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import QtCore
import io.calamares.core 1.0
import "file:///run/pikko-installer/prep.js" as Prep
import "palette.js" as P

Item {
    id: root
    readonly property var w: Prep.data.words.finish
    // The installer leaves a note here when the driver step did not finish (Settings ini, like choice.ini).
    property string driversState: ""
    Settings { id: result; location: "file:///run/pikko-installer/result.ini"; category: "pikko" }
    // As drawn (KB board InstDone): the title, what to do next, the Plutos mark, and "Restart
    // now". That button does what Calamares's own Done does (ViewManager.quit at the very end): the
    // pikko-installer launcher restarts the computer once the window closes.
    Rectangle { anchors.fill: parent; color: P.page }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Text { text: root.w.title; color: P.ink; Layout.fillWidth: true; wrapMode: Text.WordWrap
            font { family: P.font_heading; pixelSize: 28; weight: Font.DemiBold }
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Text { Layout.fillWidth: true; Layout.topMargin: 8; wrapMode: Text.WordWrap; color: P.quiet; font { family: P.font_body; pixelSize: 16 }
            lineHeight: 1.25
            text: root.w.body; Accessible.role: Accessible.StaticText; Accessible.name: text }
        RowLayout {
            visible: root.driversState === "later" || root.driversState === "failed"
            Layout.fillWidth: true; Layout.topMargin: 16
            spacing: 9
            // a red dot only when the drivers could not be installed (on white, red is never the words' colour)
            Rectangle { visible: root.driversState === "failed"; Layout.alignment: Qt.AlignTop; Layout.topMargin: 7; width: 7; height: 7; radius: 3.5; color: P.needs_you }
            Text { Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.ink; font { family: P.font_body; pixelSize: 15 }
                text: root.driversState === "failed" ? root.w.drivers_failed : root.w.drivers_later
                Accessible.role: Accessible.StaticText; Accessible.name: text }
        }
        Item {
            Layout.fillWidth: true; Layout.fillHeight: true
            Image {
                anchors.centerIn: parent
                width: 150; height: 150
                source: "logo.png"
                sourceSize { width: 300; height: 300 }
                smooth: true
                Accessible.role: Accessible.Graphic; Accessible.name: "Plutos"
            }
        }
        Button {
            id: restart
            text: root.w.restart
            Layout.bottomMargin: 8
            leftPadding: 18; rightPadding: 18
            implicitHeight: 44
            Accessible.name: text
            onClicked: { try { ViewManager.quit() } catch (e) { console.log("PIKKO quit unavailable: " + e) } }
            contentItem: Text { text: restart.text; color: P.on_brand; font { family: P.font_body; pixelSize: 14; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
            background: Rectangle { color: P.brand; radius: 9 }
        }
    }
    function onActivate() { result.sync(); root.driversState = result.value("drivers", ""); console.log("PIKKO finish shown") }
}
