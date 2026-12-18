// pikko-progress: the stages in plain words, shown before the install starts (the Next button
// says Install). When resume_detect found an unfinished install the screen says so and lists the
// stages already done; the password is asked again (it is never saved, R11).
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.calamares.core 1.0
import "file:///run/pikko-installer/prep.js" as Prep
import "palette.js" as P

Item {
    id: root
    readonly property var w: Prep.data.words.progress
    readonly property var names: Prep.data.words.stages
    readonly property var resume: Prep.data.resume
    function isDone(id) { return resume && resume.done && resume.done.indexOf(id) >= 0 }
    Rectangle { anchors.fill: parent; color: P.night }
    ColumnLayout {
        anchors { fill: parent; margins: 40 }
        spacing: 12
        Text { text: root.resume ? root.w.resume_title : root.w.title; color: P.mist
            font { family: P.font_heading; pixelSize: 28; weight: Font.DemiBold }
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Text { Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.muted; font { family: P.font_body; pixelSize: 17 }
            text: root.resume ? root.w.resume_body : root.w.intro
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Repeater {
            model: Prep.data.stages
            delegate: Text {
                required property string modelData
                color: root.isDone(modelData) ? P.working : P.mist
                font { family: P.font_body; pixelSize: 17 }
                text: (root.isDone(modelData) ? "✓  " : "•  ") + root.names[modelData] + (root.isDone(modelData) ? " (" + root.w.done_mark + ")" : "")
                Accessible.role: Accessible.StaticText; Accessible.name: text
            }
        }
        Text { visible: root.resume !== null && root.resume !== undefined; color: P.brand_on_dark
            font { family: P.font_body; pixelSize: 18; weight: Font.DemiBold }
            text: root.w.resume_hint
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Item { Layout.fillHeight: true }
    }
    function onActivate() { console.log("PIKKO progress resume=" + (root.resume ? "yes" : "no")) }
}
