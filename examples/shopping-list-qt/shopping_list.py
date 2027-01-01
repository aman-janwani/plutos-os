#!/usr/bin/env python3
"""Shopping list, in Qt: an example app.

The shopping list example again, written with Qt 6 widgets (PySide6) in
place of GTK 4. It does the same things, and the comments marked 1 to 5 are
the same five things the documentation explains, done the Qt way.

    pip install PySide6
    python3 shopping_list.py
"""

import sys

from PySide6.QtGui import QIcon
from PySide6.QtWidgets import (
    QApplication,
    QCheckBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QScrollArea,
    QVBoxLayout,
    QWidget,
)

APP_ID = "org.example.ShoppingListQt"


class Window(QWidget):
    def __init__(self) -> None:
        super().__init__()
        self.setWindowTitle("Shopping list")
        self.resize(420, 480)

        # 1. Every field has a name. The label is the field's buddy, so Qt
        #    gives the field the label's words ("Item", without the &) as its
        #    name, and Alt+I goes to it. The description says what Enter does.
        label = QLabel("&Item")
        self.item = QLineEdit()
        label.setBuddy(self.item)
        self.item.setAccessibleDescription("Press Enter to add it to the list")
        self.item.returnPressed.connect(self.add)

        # 2. A button with only a picture gets a name of its own.
        add = QPushButton(QIcon.fromTheme("list-add"), "")
        add.setAccessibleName("Add")
        add.clicked.connect(self.add)

        # 3. Real controls: a check box, not a picture of one. The rows sit in
        #    a scroll area, named like any other part a person can reach.
        self.rows: list[QCheckBox] = []
        self.list = QVBoxLayout()
        self.list.addStretch()
        box = QWidget()
        box.setLayout(self.list)
        scroll = QScrollArea()
        scroll.setWidget(box)
        scroll.setWidgetResizable(True)
        scroll.setAccessibleName("Items to buy")

        # 4. A button says what it does. "Delete" makes Plutos ask first;
        #    "OK" or "Done" would hide what is about to happen.
        self.delete = QPushButton("Delete ticked items")
        self.delete.setEnabled(False)
        self.delete.clicked.connect(self.delete_ticked)

        # 5. What happened is written down, not only shown by a colour. A
        #    label's text is its accessible name, and setText tells Qt's
        #    accessibility that the name changed. Plutos reads the new words
        #    at its next look; through AT-SPI they arrive as a name change of
        #    the label. Qt has no live region: Orca does not speak a change
        #    to a label that has no focus, and says the words when the person
        #    reads that part of the window.
        self.status = QLabel("The list is empty")

        row = QHBoxLayout()
        row.addWidget(self.item)
        row.addWidget(add)
        page = QVBoxLayout(self)
        page.setContentsMargins(18, 18, 18, 18)
        page.setSpacing(12)
        page.addWidget(label)
        page.addLayout(row)
        page.addWidget(scroll, 1)
        page.addWidget(self.delete)
        page.addWidget(self.status)
        self.item.setFocus()

    def changed(self) -> None:
        ticked = sum(r.isChecked() for r in self.rows)
        self.delete.setEnabled(ticked > 0)
        if self.rows:
            self.status.setText(f"{len(self.rows)} on the list, {ticked} ticked")
        else:
            self.status.setText("The list is empty")

    def add(self) -> None:
        text = self.item.text().strip()
        if not text:
            return
        check = QCheckBox(text)
        check.toggled.connect(self.changed)
        self.rows.append(check)
        self.list.insertWidget(self.list.count() - 1, check)
        self.item.clear()
        self.item.setFocus()
        self.changed()

    def delete_ticked(self) -> None:
        for row in [r for r in self.rows if r.isChecked()]:
            self.rows.remove(row)
            self.list.removeWidget(row)
            row.deleteLater()
        self.changed()


def main() -> int:
    app = QApplication(sys.argv)
    app.setApplicationName("shopping-list-qt")
    app.setDesktopFileName(APP_ID)
    window = Window()
    window.show()
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
