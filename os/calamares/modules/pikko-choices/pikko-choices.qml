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

    component Card: Rectangle {
        property alias contentColumn: col.data
        Layout.fillWidth: true
        implicitHeight: col.implicitHeight + 24
        color: P.surface; radius: 12; border.color: P.line; border.width: 1
        ColumnLayout { id: col; anchors { fill: parent; margins: 12 } spacing: 6 }
    }
    component Words: Text {
        Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.muted
        font { family: P.font_body; pixelSize: 15 }
        Accessible.role: Accessible.StaticText; Accessible.name: text
    }
    // Inline components do not see this file's ids, so a Pick gets the current choice and reports clicks.
    component Pick: RadioButton {
        id: rb
        property string key
        property string current
        signal picked(string k)
        checked: current === key
        onClicked: picked(key)
        font { family: P.font_body; pixelSize: 18; weight: Font.DemiBold }
        Accessible.name: text
        contentItem: Text { text: rb.text; leftPadding: rb.indicator.width + 10; color: rb.enabled ? P.mist : P.muted; font: rb.font; verticalAlignment: Text.AlignVCenter }
    }

    Rectangle { anchors.fill: parent; color: P.night }
    ScrollView {
        anchors { fill: parent; margins: 24 }
        contentWidth: availableWidth
        ColumnLayout {
            width: parent.width
            spacing: 10
            Text { text: root.w.title; color: P.mist; font { family: P.font_heading; pixelSize: 26; weight: Font.DemiBold }
                Accessible.role: Accessible.StaticText; Accessible.name: text }
            Card {
                visible: root.drives.length > 1
                contentColumn: [
                    Text { text: root.w.drive_title; color: P.mist; Layout.fillWidth: true
                        font { family: P.font_body; pixelSize: 18; weight: Font.DemiBold }
                        Accessible.role: Accessible.StaticText; Accessible.name: text },
                    Words { text: root.w.drive_body },
                    Repeater {
                        model: root.drives
                        delegate: RadioButton {
                            id: dr
                            required property var modelData
                            Layout.fillWidth: true
                            checked: root.pickedId === modelData.id
                            onClicked: root.pickDrive(modelData.id)
                            text: modelData.model + ", " + modelData.size_gb + ", " + root.w.drive_serial.replace("{serial}", modelData.serial)
                                  + (modelData.windows ? ", " + root.w.drive_windows : "")
                            font { family: P.font_body; pixelSize: 16 }
                            Accessible.name: text
                            contentItem: Text { text: dr.text; leftPadding: dr.indicator.width + 10; wrapMode: Text.WordWrap; color: P.mist; font: dr.font; verticalAlignment: Text.AlignVCenter }
                        }
                    }
                ]
            }
            Card {
                visible: root.selected !== "try"
                contentColumn: [
                    CheckBox {
                        id: driversBox
                        text: root.w.drivers_label
                        checked: Prep.data.drivers_default === true
                        onToggled: root.save()
                        font { family: P.font_body; pixelSize: 16; weight: Font.DemiBold }
                        Accessible.name: text
                        contentItem: Text { text: driversBox.text; leftPadding: driversBox.indicator.width + 10; wrapMode: Text.WordWrap; color: P.mist; font: driversBox.font; verticalAlignment: Text.AlignVCenter }
                    },
                    Words { text: root.w.drivers_body },
                    CheckBox {
                        id: testingBox
                        text: root.w.testing_label
                        checked: false
                        onToggled: root.save()
                        font { family: P.font_body; pixelSize: 16; weight: Font.DemiBold }
                        Accessible.name: text
                        contentItem: Text { text: testingBox.text; leftPadding: testingBox.indicator.width + 10; wrapMode: Text.WordWrap; color: P.mist; font: testingBox.font; verticalAlignment: Text.AlignVCenter }
                    },
                    Words { text: root.w.testing_body }
                ]
            }
            Card {
                contentColumn: [
                    Pick { text: root.w.try_title; key: "try"; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.try_body }
                ]
            }
            Card {
                contentColumn: [
                    Pick { text: root.w.beside_title + (root.besideOk ? "  (" + root.w.recommended + ")" : "  (" + root.w.unavailable + ")"); key: "beside"; enabled: root.besideOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.beside_body },
                    Words { visible: root.besideOk && root.maxGb >= root.minGb; text: root.w.slider_free.replace("{free}", root.maxGb) },
                    Slider {
                        id: slider
                        visible: root.besideOk && root.maxGb >= root.minGb
                        Layout.fillWidth: true
                        from: root.minGb; to: Math.max(root.minGb, root.maxGb)
                        stepSize: 1; snapMode: Slider.SnapAlways
                        value: Math.min(Math.max(root.minGb, 100), Math.max(root.minGb, root.maxGb))
                        onMoved: root.save()
                        Accessible.name: root.w.slider_label
                    },
                    Words { visible: slider.visible; color: P.working; text: root.w.slider_value.replace("{gb}", Math.round(slider.value)) },
                    // The steps to make room (not_enough_space) show right here, with Replace offered below.
                    Text { visible: root.shortage !== null; Layout.fillWidth: true; wrapMode: Text.WordWrap; color: P.warn
                        font { family: P.font_body; pixelSize: 16; weight: Font.DemiBold }
                        text: root.shortage ? root.shortage.title : ""; Accessible.role: Accessible.StaticText; Accessible.name: text },
                    Words { visible: root.shortage !== null; color: P.mist; text: root.shortage ? root.shortage.body : "" }
                ]
            }
            Card {
                contentColumn: [
                    Pick { text: root.w.replace_title; key: "replace"; enabled: root.installOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.replace_body },
                    Words { visible: root.installOk; color: P.mist; text: root.w.replace_name_label + ": " + root.disk.name },
                    Words { visible: root.installOk && root.disk.serial !== ""; color: P.mist; text: root.w.drive_serial.replace("{serial}", root.disk.serial) },
                    TextField {
                        id: nameField
                        visible: root.installOk
                        Layout.fillWidth: true
                        placeholderText: root.w.replace_name_hint
                        color: P.mist; font { family: P.font_body; pixelSize: 16 }
                        background: Rectangle { color: P.night; radius: 6; border.color: P.field_line }
                        onTextChanged: { root.replaceArmed = false; if (root.selected === "replace") root.save() }
                        Accessible.name: root.w.replace_name_label
                    },
                    Button {
                        id: replaceBtn
                        visible: root.installOk
                        text: root.w.replace_button
                        enabled: root.nameOk
                        Accessible.name: text
                        onClicked: { root.selected = "replace"; root.replaceArmed = true; root.save() }
                        padding: 10
                        contentItem: Text { text: replaceBtn.text; color: replaceBtn.enabled ? P.on_brand : P.muted; font { family: P.font_body; pixelSize: 16; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter }
                        background: Rectangle { color: replaceBtn.enabled ? P.brand : P.surface; radius: 8; border.color: P.line }
                    },
                    Words { visible: root.replaceArmed; color: P.warn; text: root.w.replace_chosen.replace("{name}", root.disk.name + (root.disk.serial !== "" ? " (" + root.w.drive_serial.replace("{serial}", root.disk.serial) + ")" : "")) }
                ]
            }
            Card {
                contentColumn: [
                    Pick { text: root.w.advanced_title; key: "advanced"; enabled: root.installOk; current: root.selected; onPicked: (k) => root.selected = k },
                    Words { text: root.w.advanced_body },
                    Button {
                        id: advancedBtn
                        visible: root.installOk
                        text: root.w.advanced_button
                        Accessible.name: text
                        onClicked: { root.selected = "advanced"; root.advancedArmed = true; root.save() }
                        padding: 10
                        contentItem: Text { text: advancedBtn.text; color: P.on_brand; font { family: P.font_body; pixelSize: 16; weight: Font.DemiBold } horizontalAlignment: Text.AlignHCenter }
                        background: Rectangle { color: P.brand; radius: 8; border.color: P.line }
                    },
                    Words { visible: root.advancedArmed; color: P.warn; text: root.w.advanced_chosen }
                ]
            }
        }
    }
    function onActivate() { save(); console.log("PIKKO choices mode=" + root.selected + " beside=" + root.besideOk) }
    function onLeave() { save() }
}
