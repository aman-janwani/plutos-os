// pikko-choices: Try / Install beside / Replace / Advanced, in plain words. The slider is limited
// to the free space already on the disk (Plutos never shrinks Windows, so there is nothing to
// grow). Not enough room shows the not_enough_space screen with the steps and offers Replace.
// Replace stays disabled until the drive's name is typed exactly. The choice is handed to
// Advanced (ruling P32) is a separate Calamares run with its own partition and mount modules: its
// button saves the armed choice; the launcher (run-calamares) then closes this window, because a view
// cannot, and starts the second run.
// pikko-job through a settings file (non-secret; a QML view cannot write global storage).
import QtQuick
import QtCore
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.calamares.core 1.0
import "file:///run/pikko-installer/prep.js" as Prep
import "palette.js" as P

Item {
    id: root
    readonly property var w: Prep.data.words.choices
    // Every drive was checked by prep.py before Calamares started (a view cannot run programs):
    // picking another drive switches to that drive's own result, so the options and refusals follow it.
    property string pickedId: Prep.data.disk.id
    readonly property var drives: Prep.data.disks
    readonly property var view: Prep.data.views[pickedId] !== undefined ? Prep.data.views[pickedId] : Prep.data
    readonly property var disk: view.disk
    readonly property bool installOk: view.install_enabled
    readonly property bool besideOk: view.beside_enabled
    readonly property var shortage: {
        var s = view.soft
        for (var i = 0; i < s.length; i++) if (s[i].id === "not_enough_space" || s[i].id === "no_uefi_windows") return s[i]
        return null
    }
    readonly property int minGb: Math.ceil(disk.need_mb / 1024)
    readonly property int maxGb: Math.floor(disk.free_mb / 1024)
    property string selected: besideOk ? "beside" : "try"
    function pickDrive(id) {
        if (id === pickedId) return
        pickedId = id
        nameField.text = ""
        replaceArmed = false
        advancedArmed = false
        slider.value = Math.min(Math.max(minGb, 100), Math.max(minGb, maxGb))
        selected = besideOk ? "beside" : "try"
        save()
    }
    property bool replaceArmed: false
    property bool advancedArmed: false
    readonly property bool nameOk: nameField.text === disk.name && disk.name !== ""

    Settings { id: choice; location: "file:///run/pikko-installer/choice.ini"; category: "pikko"
        property string mode: "none"; property int linux_mb: 0; property string typed_name: ""; property string disk_id: ""; property bool drivers: false; property bool testing: false }

    function save() {
        var m = root.selected
        if (m === "replace" && !root.replaceArmed) m = "none"
        if (m === "advanced" && !root.advancedArmed) m = "none"
        choice.mode = m
        choice.linux_mb = Math.round(slider.value) * 1024
        choice.typed_name = m === "replace" ? nameField.text : ""
        choice.disk_id = disk.id
        choice.drivers = driversBox.checked
        // Off by default, and never part of the Try choice (nothing is installed there).
        choice.testing = root.selected !== "try" && testingBox.checked
        choice.sync()
    }
    onSelectedChanged: save()
    onReplaceArmedChanged: save()
    function closeInstaller() { try { ViewManager.quit() } catch (e) { console.log("PIKKO quit unavailable: " + e) } }

    // As drawn (KB board InstDisk): each option is a white card with a round mark; the chosen one
    // has a blue edge. The words of an option line up under its name.
    component Card: Rectangle {
        property alias contentColumn: col.data
        property bool chosen: false
        Layout.fillWidth: true
        implicitHeight: col.implicitHeight + 36
        color: P.page; radius: 14
        border.color: chosen ? P.brand : P.edge; border.width: chosen ? 2 : 1
        ColumnLayout { id: col; anchors { fill: parent; leftMargin: 20; rightMargin: 20; topMargin: 18; bottomMargin: 18 } spacing: 6 }
    }
    component Words: Text {
        Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.quiet
        leftPadding: 34 // under the option's name, past its round mark
        font { family: P.font_body; pixelSize: 14 }
        lineHeight: 1.2
        Accessible.role: Accessible.StaticText; Accessible.name: text
    }
    // Something to look at before going on: a red dot beside the words (on white, red is never
    // the words' own colour).
    component Note: RowLayout {
        property alias text: noteText.text
        property bool strong: true
        Layout.fillWidth: true; Layout.leftMargin: 34; Layout.topMargin: 4
        spacing: 9
        Rectangle { Layout.alignment: Qt.AlignTop; Layout.topMargin: 7; width: 7; height: 7; radius: 3.5; color: P.needs_you }
        Text { id: noteText; Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.ink
            font { family: P.font_body; pixelSize: 14; weight: parent.strong ? Font.DemiBold : Font.Normal }
            Accessible.role: Accessible.StaticText; Accessible.name: text }
    }
    component Mark: Rectangle { // the round mark of an option
        property bool lit: false
        implicitWidth: 18; implicitHeight: 18; radius: 9
        color: P.page
        border.color: lit ? P.brand : P.quiet; border.width: lit ? 6 : 1.5
    }
    component Tick: Rectangle { // the square mark of a checkbox
        property bool lit: false
        implicitWidth: 18; implicitHeight: 18; radius: 5
        color: lit ? P.brand : P.page
        border.color: lit ? P.brand : P.quiet; border.width: lit ? 0 : 1.5
        Text { anchors.centerIn: parent; visible: parent.lit; text: "✓"; color: P.on_brand; font { family: P.font_body; pixelSize: 13; weight: Font.Bold } }
    }
    // Inline components do not see this file's ids, so a Pick gets the current choice and reports clicks.
    component Pick: RadioButton {
        id: rb
        property string key
        property string current
        signal picked(string k)
        checked: current === key
        onClicked: picked(key)
        Layout.fillWidth: true
        padding: 0
        font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
        Accessible.name: text
        indicator: Mark { x: rb.leftPadding; y: 1; lit: rb.checked; opacity: rb.enabled ? 1 : 0.5 }
        contentItem: Text { text: rb.text; leftPadding: 34; color: rb.enabled ? P.ink : P.quiet; font: rb.font; wrapMode: Text.WordWrap; verticalAlignment: Text.AlignVCenter }
    }
    component InButton: Button { // a button inside an option: blue when it is the one to press
        id: ab
        property bool main: true
        Layout.leftMargin: 34; Layout.topMargin: 6
        leftPadding: 18; rightPadding: 18
        implicitHeight: 40
        Accessible.name: text
        contentItem: Text { text: ab.text; color: !ab.enabled ? P.quiet : ab.main ? P.on_brand : P.ink
            font { family: P.font_body; pixelSize: 14; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        background: Rectangle { radius: 9; color: !ab.enabled ? P.soft_fill : ab.main ? P.brand : P.page
            border.color: ab.main && ab.enabled ? P.brand : P.edge; border.width: ab.main && ab.enabled ? 0 : 1 }
    }

    Rectangle { anchors.fill: parent; color: P.page }
    ScrollView {
        anchors.fill: parent
        contentWidth: availableWidth
        ColumnLayout {
            width: parent.width
            spacing: 12
            Text { text: root.w.title; color: P.ink; Layout.fillWidth: true; Layout.bottomMargin: 8; wrapMode: Text.WordWrap
                font { family: P.font_heading; pixelSize: 28; weight: Font.DemiBold }
                Accessible.role: Accessible.StaticText; Accessible.name: text }
            Card {
                visible: root.drives.length > 1
                contentColumn: [
                    Text { text: root.w.drive_title; color: P.ink; Layout.fillWidth: true
                        font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
                        Accessible.role: Accessible.StaticText; Accessible.name: text },
                    Text { text: root.w.drive_body; color: P.quiet; Layout.fillWidth: true; wrapMode: Text.WordWrap
                        font { family: P.font_body; pixelSize: 14 }
                        Accessible.role: Accessible.StaticText; Accessible.name: text },
                    Repeater {
                        model: root.drives
                        delegate: RadioButton {
                            id: dr
                            required property var modelData
                            Layout.fillWidth: true
                            Layout.topMargin: 4
                            padding: 0
                            checked: root.pickedId === modelData.id
                            onClicked: root.pickDrive(modelData.id)
                            text: modelData.model + ", " + modelData.size_gb + ", " + root.w.drive_serial.replace("{serial}", modelData.serial)
                                  + (modelData.windows ? ", " + root.w.drive_windows : "")
                            font { family: P.font_body; pixelSize: 15 }
                            Accessible.name: text
                            indicator: Mark { x: dr.leftPadding; y: 1; lit: dr.checked }
                            contentItem: Text { text: dr.text; leftPadding: 34; wrapMode: Text.WordWrap; color: P.ink; font: dr.font; verticalAlignment: Text.AlignVCenter }
                        }
                    }
                ]
            }
            Card {
                chosen: root.selected === "try"
                contentColumn: [
                    Pick { text: root.w.try_title; key: "try"; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.try_body }
                ]
            }
            Card {
                chosen: root.selected === "beside"
                contentColumn: [
                    Pick { text: root.w.beside_title + (root.besideOk ? "" : " (" + root.w.unavailable + ")"); key: "beside"; enabled: root.besideOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.beside_body },
                    Words { visible: root.besideOk && root.maxGb >= root.minGb; Layout.topMargin: 8; text: root.w.slider_free.replace("{free}", root.maxGb) },
                    Slider {
                        id: slider
                        visible: root.besideOk && root.maxGb >= root.minGb
                        Layout.fillWidth: true
                        Layout.leftMargin: 34
                        from: root.minGb; to: Math.max(root.minGb, root.maxGb)
                        stepSize: 1; snapMode: Slider.SnapAlways
                        value: Math.min(Math.max(root.minGb, 100), Math.max(root.minGb, root.maxGb))
                        onMoved: root.save()
                        Accessible.name: root.w.slider_label
                        background: Rectangle {
                            x: slider.leftPadding; y: slider.topPadding + slider.availableHeight / 2 - height / 2
                            width: slider.availableWidth; height: 6; radius: 3; color: P.hairline
                            Rectangle { width: slider.visualPosition * parent.width; height: parent.height; radius: 3; color: P.brand }
                        }
                        handle: Rectangle {
                            x: slider.leftPadding + slider.visualPosition * (slider.availableWidth - width)
                            y: slider.topPadding + slider.availableHeight / 2 - height / 2
                            implicitWidth: 20; implicitHeight: 20; radius: 10
                            color: P.page; border.color: P.brand; border.width: 2
                        }
                    },
                    Text { visible: slider.visible; Layout.fillWidth: true; leftPadding: 34; color: P.brand
                        font { family: P.font_body; pixelSize: 14; weight: Font.DemiBold }
                        text: root.w.slider_value.replace("{gb}", Math.round(slider.value))
                        Accessible.role: Accessible.StaticText; Accessible.name: text },
                    // The steps to make room (not_enough_space) show right here, with Replace offered below.
                    Note { visible: root.shortage !== null; text: root.shortage ? root.shortage.title : "" },
                    Words { visible: root.shortage !== null; color: P.ink; leftPadding: 50; text: root.shortage ? root.shortage.body : "" }
                ]
            }
            Card {
                chosen: root.selected === "replace"
                contentColumn: [
                    Pick { text: root.w.replace_title; key: "replace"; enabled: root.installOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.replace_body },
                    Words { visible: root.installOk; Layout.topMargin: 8; color: P.ink; text: root.w.replace_name_label + ": " + root.disk.name },
                    Words { visible: root.installOk && root.disk.serial !== ""; color: P.ink; text: root.w.drive_serial.replace("{serial}", root.disk.serial) },
                    RowLayout { // the name field with its button beside it, so Advanced stays in view
                        visible: root.installOk
                        Layout.fillWidth: true
                        Layout.leftMargin: 34
                        Layout.topMargin: 4
                        spacing: 10
                        TextField {
                            id: nameField
                            Layout.fillWidth: true
                            implicitHeight: 46
                            leftPadding: 14; rightPadding: 14
                            placeholderText: root.w.replace_name_hint
                            placeholderTextColor: P.quiet
                            color: P.ink; font { family: P.font_body; pixelSize: 15 }
                            background: Rectangle { color: P.page; radius: 10; border.color: nameField.activeFocus ? P.brand : P.field_line; border.width: 1 }
                            onTextChanged: { root.replaceArmed = false; if (root.selected === "replace") root.save() }
                            Accessible.name: root.w.replace_name_label
                        }
                        InButton {
                            id: replaceBtn
                            Layout.leftMargin: 0; Layout.topMargin: 0
                            implicitHeight: 46
                            text: root.w.replace_button
                            enabled: root.nameOk
                            onClicked: { root.selected = "replace"; root.replaceArmed = true; root.save() }
                        }
                    },
                    Note { visible: root.replaceArmed; text: root.w.replace_chosen.replace("{name}", root.disk.name + (root.disk.serial !== "" ? " (" + root.w.drive_serial.replace("{serial}", root.disk.serial) + ")" : "")) }
                ]
            }
            Card {
                chosen: root.selected === "advanced"
                contentColumn: [
                    Pick { text: root.w.advanced_title; key: "advanced"; enabled: root.installOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.advanced_body },
                    InButton {
                        id: advancedBtn
                        visible: root.installOk
                        main: false
                        text: root.w.advanced_button
                        onClicked: { root.selected = "advanced"; root.advancedArmed = true; root.save() }
                    },
                    Note { visible: root.advancedArmed; strong: false; text: root.w.advanced_chosen }
                ]
            }
            // Only for an install: drivers, and test builds for the people who help test.
            Card {
                visible: root.selected !== "try"
                contentColumn: [
                    CheckBox {
                        id: driversBox
                        text: root.w.drivers_label
                        checked: Prep.data.drivers_default === true
                        onToggled: root.save()
                        Layout.fillWidth: true
                        padding: 0
                        font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
                        Accessible.name: text
                        indicator: Tick { x: driversBox.leftPadding; y: 1; lit: driversBox.checked }
                        contentItem: Text { text: driversBox.text; leftPadding: 34; wrapMode: Text.WordWrap; color: P.ink; font: driversBox.font; verticalAlignment: Text.AlignVCenter }
                    },
                    Words { text: root.w.drivers_body },
                    CheckBox {
                        id: testingBox
                        text: root.w.testing_label
                        checked: false
                        onToggled: root.save()
                        Layout.fillWidth: true
                        Layout.topMargin: 10
                        padding: 0
                        font { family: P.font_body; pixelSize: 15; weight: Font.DemiBold }
                        Accessible.name: text
                        indicator: Tick { x: testingBox.leftPadding; y: 1; lit: testingBox.checked }
                        contentItem: Text { text: testingBox.text; leftPadding: 34; wrapMode: Text.WordWrap; color: P.ink; font: testingBox.font; verticalAlignment: Text.AlignVCenter }
                    },
                    Words { text: root.w.testing_body }
                ]
            }
            Item { implicitHeight: 12 }
        }
    }
    function onActivate() { save(); console.log("PIKKO choices mode=" + root.selected + " beside=" + root.besideOk) }
    function onLeave() { save() }
}
