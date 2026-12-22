// The steps down the left of the installer's window, as drawn (KB board InstDisk): the Plutos
// wordmark, then one line per step with a dot: green when it is done, blue for the step you are
// on, grey for the steps to come. The names are Calamares's own and the labels of our pages, but
// for "Users", which the drawing calls "You". "Install" (the page before the install) and the
// install itself are one step; the last page ("All done") is not listed: every step is done then.
// Calamares draws this beside the pages, so it also draws the window's left part: the blue frame
// round the window (`frame`, the same 40 px as in stylesheet.qss) and the two left corners.
import QtQuick
import io.calamares.ui 1.0
import io.calamares.core 1.0
import "palette.js" as P

Rectangle {
    id: bar
    color: P.surround // the frame round the window
    readonly property int frame: 40
    readonly property var drawnNames: ({ "Users": "You" })
    readonly property string unlisted: "All done"
    property var names: []
    function setName(i, n) { var a = bar.names.slice(); a[i] = n; bar.names = a }
    // [{ name, first, last }]: a run of steps with the same name is one line
    readonly property var steps: {
        var out = []
        for (var i = 0; i < names.length; i++) {
            var n = names[i]
            if (n === undefined || n === "") continue
            if (drawnNames[n] !== undefined) n = drawnNames[n]
            if (n === unlisted) continue
            var prev = out.length > 0 ? out[out.length - 1] : null
            if (prev !== null && prev.name === n && prev.last === i - 1) prev.last = i
            else out.push({ name: n, first: i, last: i })
        }
        return out
    }

    // Reads the steps' names from Calamares's list of steps.
    Repeater {
        model: ViewManager
        delegate: Item {
            visible: false
            property string stepName: display
            onStepNameChanged: bar.setName(index, stepName)
            Component.onCompleted: bar.setName(index, stepName)
        }
    }

    Rectangle { // the window's left part: round on the left, square where the pages start
        anchors { top: parent.top; bottom: parent.bottom; left: parent.left; margins: bar.frame }
        width: parent.width + 40
        radius: 20
        color: P.page
    }
    Rectangle { anchors { top: parent.top; bottom: parent.bottom; right: parent.right; margins: bar.frame; rightMargin: 0 } width: 1; color: P.hairline }

    Image {
        x: bar.frame + 32; y: bar.frame + 37; width: 109; height: 29
        source: "wordmark.png"
        sourceClipRect: Qt.rect(92, 5, 862, 225) // the letters of the 1040 x 240 picture
        fillMode: Image.PreserveAspectFit
        smooth: true; mipmap: true
        Accessible.role: Accessible.Graphic
        Accessible.name: "Plutos"
    }

    Column {
        x: bar.frame + 32; y: bar.frame + 100
        width: parent.width - bar.frame - 64
        Repeater {
            model: bar.steps
            delegate: Item {
                required property var modelData
                readonly property int at: ViewManager.currentStepIndex
                readonly property bool here: at >= modelData.first && at <= modelData.last
                readonly property bool done: at > modelData.last
                width: parent.width
                height: 40.5
                Rectangle {
                    id: dot
                    width: 7; height: 7; radius: 3.5
                    anchors.verticalCenter: parent.verticalCenter
                    color: parent.here ? P.brand : parent.done ? P.working : P.step_ahead
                }
                Text {
                    anchors { left: dot.right; leftMargin: 12; right: parent.right; verticalCenter: parent.verticalCenter }
                    text: parent.modelData.name
                    elide: Text.ElideRight
                    color: parent.here ? P.ink : P.quiet
                    font { family: P.font_body; pixelSize: 15; weight: parent.here ? Font.DemiBold : Font.Normal }
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text + (parent.here ? ", now" : parent.done ? ", done" : "")
                }
            }
        }
    }
}
