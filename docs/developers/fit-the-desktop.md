# Fit into the desktop

How to give your app a launcher, an icon, notifications and a tray icon on Plutos. All of it follows the freedesktop standards, so the same work counts on other Linux desktops.

## The app id

Pick an id, such as `com.yourname.YourApp`: a web address that you own, backwards. Then use the same id in four places:

1. the window's app id, which is the `application_id` in GTK, or `QGuiApplication::setDesktopFileName` in Qt;
2. the launcher's file name: `com.yourname.YourApp.desktop`;
3. the icon's file name;
4. your package on Flathub or elsewhere.

Plutos uses it to show your name and icon beside your window, and people use it to hide your app from the assistant. Changing it later looks like a new app to everyone, so pick it once.

If the window's app id can't match the launcher's name, put the window's id in the launcher as `StartupWMClass`.

## The launcher

```ini
[Desktop Entry]
Type=Application
Name=Shopping list
Comment=Write down what to buy
Exec=shopping-list
Icon=org.example.ShoppingList
Categories=Utility;
Keywords=groceries;shop;
StartupNotify=true
```

Check it with `desktop-file-validate`. Put it in one of these folders:

| For | Launcher | Icon |
|---|---|---|
| Yourself | `~/.local/share/applications` | `~/.local/share/icons/hicolor/scalable/apps` |
| Everyone, from a package | `/usr/share/applications` | `/usr/share/icons/hicolor/scalable/apps` |

## Notifications

Use the normal `org.freedesktop.Notifications` service, through `Gio.Notification`, `QSystemTrayIcon::showMessage`, `libnotify` or the web's `Notification`.

Send the `desktop-entry` hint with your app id. Without it, Plutos goes by your app's name, and the person's settings for your app may not apply.

| | On Plutos |
|---|---|
| Text | Plain. `<b>` is shown as `<b>` |
| Pictures | Not shown |
| Title, text | Cut at 200 and 1,000 characters. At most 8 lines |
| Buttons | Up to 3, besides a click on the notification itself |
| How long it stays | 5 seconds, then it moves to the history |
| Your own time limit | Respected. When it's over, the notification closes. `0` stays until the person closes it |
| On screen at once | 3. The others wait |
| Quiet hours | Hold every notification back, except those marked critical |

Notifications aren't read by the assistant.

## Tray icon

Plutos shows tray icons that use StatusNotifierItem, the standard that Qt and most toolkits speak. Old XEmbed tray icons don't appear.

- The menu can have 64 rows, and go two levels below the first.
- An icon with the status `Passive` is left out. `NeedsAttention` is marked.
- Give the item a title. It's what people hear and read.

Don't make the tray the only way to reach something.

## Now playing

A player that speaks MPRIS appears in the top bar with its title, artist and controls. If there are several, the one that's playing is shown.

## Start with the computer

Put a launcher in `~/.config/autostart`, and only when the person asks for it. Entries that a package puts in `/etc/xdg/autostart` aren't started on Plutos, apart from a short list that the system needs.

## Telling Plutos apart

Please don't change what your app does because it runs on Plutos. If you really have to know, `XDG_CURRENT_DESKTOP` is `Pikko:wlroots`.

## Screenshots, files and screen sharing

- The session runs on Wayland. Apps written for X11 run through XWayland.
- An app can't take pictures of the screen by itself. Ask through the desktop portal (`org.freedesktop.portal.Screenshot`, `ScreenCast`), and the person chooses.
- While the screen is shared, the assistant doesn't work on it unless the person allowed that for the job.
