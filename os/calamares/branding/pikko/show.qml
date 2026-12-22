// Shown while the install runs, as drawn (KB board InstGo): what is happening, what to keep doing,
// and the Plutos mark. Calamares draws the progress bar below this. Plain words, no jargon.
// The colours are values of palette.toml (a slideshow cannot import palette.js).
import QtQuick
import calamares.slideshow 1.0

Presentation {
    id: presentation
    Slide {
        Rectangle { anchors.fill: parent; color: "#FFFFFF" }
        Column {
            id: words
            anchors { left: parent.left; right: parent.right; top: parent.top }
            spacing: 8
            Text {
                width: parent.width
                wrapMode: Text.WordWrap
                color: "#12151C"
                font { family: "Inter Display"; pixelSize: 28; weight: Font.DemiBold }
                text: "Installing Plutos OS"
                Accessible.name: text
                Accessible.role: Accessible.StaticText
            }
            Text {
                width: parent.width
                wrapMode: Text.WordWrap
                color: "#666D7C"
                font { family: "Inter"; pixelSize: 16 }
                text: "Keep the computer plugged in and leave the USB stick in. This can take a while."
                Accessible.name: text
                Accessible.role: Accessible.StaticText
            }
        }
        Image {
            anchors { horizontalCenter: parent.horizontalCenter; verticalCenter: parent.verticalCenter; verticalCenterOffset: words.height / 2 }
            width: 150; height: 150
            source: "logo.png"
            sourceSize { width: 300; height: 300 }
            smooth: true
            Accessible.role: Accessible.Graphic
            Accessible.name: "Plutos"
        }
    }
}
