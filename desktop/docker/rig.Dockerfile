# Headless test rig for the Plutos desktop: labwc on the wlroots headless
# backend, GTK 4 + gtk4-layer-shell + WebKitGTK 6, grim, wtype, wlr-randr,
# wl-clipboard, swaylock, wl-mirror, AT-SPI and python3-dbusmock. No GPU and
# no screen.
# Nothing is copied in: desktop/docker/rig-run.sh mounts the repository at /src.
#   desktop/docker/rig-run.sh desktop/docker/rig/selftest.sh
FROM ubuntu:26.04

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl pkg-config procps \
      dbus-daemon \
      labwc \
      libgtk-4-dev libgtk4-layer-shell-dev libwebkitgtk-6.0-dev \
      grim wtype wlr-randr \
      python3-dbusmock python3-pyatspi gir1.2-atspi-2.0 at-spi2-core \
      python3-gi python3-pil libnotify-bin \
      mesa-libgallium libgl1-mesa-dri libegl1 \
      shellcheck \
      wayland-utils xkb-data libxkbcommon-dev libglib2.0-bin gir1.2-gtk-4.0 gir1.2-webkit-6.0 jq \
 && rm -rf /var/lib/apt/lists/*

# Sign-in work (sub-project 3): session lock, PAM, gcr prompts, D-Bus mocks.
# (resolute has no libgcr-base-3-dev; libgcr-3-dev ships gcr-base-3.pc.)
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      libgtk4-layer-shell-dev wayland-utils \
      libpam0g-dev libpam-modules \
      libgcr-3-dev gir1.2-gcr-3 \
      python3-dbusmock python3-dbus \
 && rm -rf /var/lib/apt/lists/*

# pam-client's pam-sys generates its bindings with bindgen, which needs libclang.
RUN apt-get update \
 && apt-get install -y --no-install-recommends libclang-dev \
 && rm -rf /var/lib/apt/lists/*

# A PAM service whose only secret is the passphrase a test wrote this run
# (never committed): pikko-test-auth exits 0 only if the typed text equals the
# contents of /etc/pikko-test/passphrase, byte for byte. An empty or missing
# file authenticates nobody. pam_exec fails with PAM_SYSTEM_ERR, so the stack
# turns a failed script into PAM_AUTH_ERR (pam_deny), like a real password check.
RUN install -d -o ubuntu -g ubuntu -m 0755 /etc/pikko-test \
 && install -d -m 0755 /usr/local/libexec \
 && printf '%s\n' \
      'auth    [success=1 default=ignore] pam_exec.so expose_authtok quiet /usr/local/libexec/pikko-test-auth' \
      'auth    requisite pam_deny.so' \
      'auth    required pam_permit.so' \
      'account required pam_permit.so' > /etc/pam.d/pikko-test
RUN printf '%s\n' \
      '#!/usr/bin/python3 -I' \
      'import hmac, os, sys, time' \
      'typed = sys.stdin.buffer.read()' \
      'if os.path.exists("/etc/pikko-test/slow"):' \
      '    time.sleep(3)' \
      'if typed.endswith(b"\0"):' \
      '    typed = typed[:-1]' \
      'try:' \
      '    with open("/etc/pikko-test/passphrase", "rb") as f:' \
      '        want = f.read()' \
      'except OSError:' \
      '    sys.exit(1)' \
      'sys.exit(0 if want and hmac.compare_digest(typed, want) else 1)' \
      > /usr/local/libexec/pikko-test-auth \
 && chmod 0755 /usr/local/libexec/pikko-test-auth

# Tests run as the image's unprivileged `ubuntu` user (rig-run.sh), so the
# toolchain lives outside /root and cargo's home belongs to that user.
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
ENV PATH=/usr/local/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf --retry 5 --retry-all-errors --connect-timeout 30 https://sh.rustup.rs -o /tmp/rustup.sh \
      && sh /tmp/rustup.sh -y --no-modify-path --profile minimal --default-toolchain 1.93.1 \
           --component rustfmt,clippy \
 && chown -R ubuntu:ubuntu "$CARGO_HOME"

# Session plumbing (SP1 Task 6): desktop-file-validate for the login-screen
# entry (systemd-analyze and wayland-info are already in the image).
RUN apt-get update \
 && apt-get install -y --no-install-recommends desktop-file-utils \
 && rm -rf /var/lib/apt/lists/*

# Printers and scanners (sub-project 4 Task 5): CUPS client tools, ipptool and
# ippfind, and a CUPS daemon whose output the parser fixtures are recorded from.
RUN apt-get update \
 && apt-get install -y --no-install-recommends cups cups-client cups-ipp-utils sane-utils poppler-utils \
 && rm -rf /var/lib/apt/lists/*

# Built-in apps (sub-project 5): VTE for the Terminal, zsh for its shell
# integration, gvfs for Files (trash, drives, network folders), desktop-file-utils
# for the app entries.
# Sub-project 7: HEIC, GStreamer, MPRIS, desktop-file and PDF checks.
# libheif-plugin-libde265 is in universe (accepted by the founder).
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      libvte-2.91-gtk4-dev libflatpak-dev zsh gvfs-backends gvfs-daemons \
      desktop-file-utils libheif-dev libheif-plugin-libde265 libheif-plugin-aomdec \
      libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
      gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
      gstreamer1.0-pipewire gstreamer1.0-gtk4 gstreamer1.0-tools \
      playerctl v4l-utils poppler-utils python3-dbusmock \
 && rm -rf /var/lib/apt/lists/*

# The command bar's clipboard history (SP1 Task 22): wl-copy and wl-paste
# drive and read the selection through data control.
RUN apt-get update \
 && apt-get install -y --no-install-recommends wl-clipboard \
 && rm -rf /var/lib/apt/lists/*

# The lock screen stopgap (SP1 Task 23): the shell runs swaylock with
# Plutos's colours; tests unlock it with SIGUSR1, swaylock's own unlock.
RUN apt-get update \
 && apt-get install -y --no-install-recommends swaylock \
 && rm -rf /var/lib/apt/lists/*

# Mirroring (SP1 Task 26): the shell runs wl-mirror while a screen mirrors
# another.
RUN apt-get update \
 && apt-get install -y --no-install-recommends wl-mirror \
 && rm -rf /var/lib/apt/lists/*

# Screen recording (SP4 Task 32): the screenshot bar runs wf-recorder. The
# rig's tests replace it with a fake that logs its argv.
RUN apt-get update \
 && apt-get install -y --no-install-recommends wf-recorder \
 && rm -rf /var/lib/apt/lists/*

# The on-screen keyboard (SP4 Task 19): the shell runs wvkbd-mobintl. The
# rig's tests may replace it with a stand-in.
RUN apt-get update \
 && apt-get install -y --no-install-recommends wvkbd \
 && rm -rf /var/lib/apt/lists/*

# Saved passwords in Plutos Browser (Task 45i): a keyring of the test's own,
# started unlocked with a throwaway password under a temporary HOME, and
# secret-tool to read back what the browser saved. Never a person's keyring.
RUN apt-get update \
 && apt-get install -y --no-install-recommends gnome-keyring libsecret-tools \
 && rm -rf /var/lib/apt/lists/*

# PAP's Qt 6 provider plugin (Task 42): desktop/pap-qt is built here
# (CMake, Qt 6 with its private headers for the window's wl_surface,
# protobuf-c, wayland-scanner) and read in a PySide6 practice app on Qt's
# Wayland platform. Rig only: nothing of it ships in the OS image.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      cmake qt6-base-dev qt6-base-private-dev qt6-wayland qt6-qpa-plugins \
      libprotobuf-c-dev protobuf-c-compiler libwayland-dev \
      python3-pyside6.qtcore python3-pyside6.qtgui python3-pyside6.qtwidgets \
 && rm -rf /var/lib/apt/lists/*
# ...and a Qt Quick page (QML Controls) of the same practice app.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      python3-pyside6.qtqml python3-pyside6.qtquick qml6-module-qtqml qml6-module-qtqml-models \
      qml6-module-qtqml-workerscript qml6-module-qtquick qml6-module-qtquick-controls \
      qml6-module-qtquick-templates qml6-module-qtquick-window qml6-module-qtquick-layouts \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /src
CMD ["bash"]
