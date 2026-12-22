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
    // As drawn (KB board InstReady): the title, what to keep doing, then the stages one per line.
    // On a Resume the stages already done have a green dot and say so.
    Rectangle { anchors.fill: parent; color: P.page }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Text { text: root.resume ? root.w.resume_title : root.w.title; color: P.ink; Layout.fillWidth: true; wrapMode: Text.WordWrap
            font { family: P.font_heading; pixelSize: 28; weight: Font.DemiBold }
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Text { Layout.fillWidth: true; Layout.topMargin: 8; wrapMode: Text.WordWrap; color: P.quiet; font { family: P.font_body; pixelSize: 16 }
            lineHeight: 1.25
            text: root.resume ? root.w.resume_body : root.w.intro
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Item { implicitHeight: 22 }
        Repeater {
            model: Prep.data.stages
            delegate: RowLayout {
                id: line
                required property string modelData
                readonly property bool done: root.isDone(modelData)
                Layout.fillWidth: true
                Layout.preferredHeight: 31
                spacing: 9
                Rectangle { visible: line.done; width: 7; height: 7; radius: 3.5; color: P.working }
                Text {
                    Layout.fillWidth: true
                    color: line.done ? P.quiet : P.ink
                    font { family: P.font_body; pixelSize: 15 }
                    text: root.names[line.modelData] + (line.done ? " (" + root.w.done_mark + ")" : "")
                    Accessible.role: Accessible.StaticText; Accessible.name: text
                }
            }
        }
        Text { visible: root.resume !== null && root.resume !== undefined; Layout.topMargin: 16; color: P.brand
            font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
            text: root.w.resume_hint
            Accessible.role: Accessible.StaticText; Accessible.name: text }
        Item { Layout.fillHeight: true }
    }
    function onActivate() { console.log("PIKKO progress resume=" + (root.resume ? "yes" : "no")) }
}
