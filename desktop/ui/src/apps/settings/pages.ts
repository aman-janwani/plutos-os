// The pages of Settings, in the order the sidebar shows them (grouped: see
// GROUPS). A page with
// `ready: false` is not shown; each page's task turns its own flag on. The ids
// are the same closed list as the host's SETTINGS_PAGES.
export type PageId =
  | "wifi"
  | "bluetooth"
  | "displays"
  | "sound"
  | "power"
  | "printers"
  | "appearance"
  | "notifications"
  | "ai"
  | "connectors"
  | "accounts"
  | "language"
  | "accessibility"
  | "input"
  | "apps"
  | "storage"
  | "updates"
  | "security"
  | "time"
  | "about"
  | "developers";

export type GroupId = "assistant" | "connections" | "computer" | "you" | "system";

/** Which tile colour a row has (`--tile-<tone>` in tokens.css; a restyle
 *  changes the tokens, not this list). */
export type Tone = "coral" | "purple" | "blue" | "slate" | "indigo" | "orange" | "green" | "magenta" | "amber" | "teal" | "navy";

export interface PageInfo {
  id: PageId;
  group: GroupId;
  label: string;
  /** The path of the row's glyph, in a 24 x 24 box, drawn as a 2 px stroke. */
  icon: string;
  tone: Tone;
  /** Words the search also matches besides the label ("internet" finds Wi-Fi). */
  keywords: string;
  ready: boolean;
}

/** The sidebar's groups, in order. */
export const GROUPS: { id: GroupId; label: string }[] = [
  { id: "assistant", label: "Assistant" },
  { id: "connections", label: "Connections" },
  { id: "computer", label: "This computer" },
  { id: "you", label: "You" },
  { id: "system", label: "System" },
];

/** The lock screen's clock style row on Appearance. Off until the lock screen
 *  reads `lock-clock-style` (cross-plan request 1, ruling 18). */
export const LOCK_OPTIONS = false;

export const PAGES: PageInfo[] = [
  { id: "ai", group: "assistant", label: "AI & privacy", icon: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z", tone: "coral", keywords: "assistant, artificial intelligence, chatbot, cloud, on device, model, gemini, chatgpt, grok, phone, remote, permissions", ready: true },
  { id: "connectors", group: "assistant", label: "Connectors", icon: "M9 7V3M15 7V3M7 7h10v4a5 5 0 0 1-10 0zM12 16v5", tone: "coral", keywords: "services, calendar, drive, notes, mcp, server, connect, apps, integrations, tools", ready: true },
  { id: "accounts", group: "assistant", label: "Accounts & family", icon: "M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM2.5 20a6.5 6.5 0 0 1 13 0M16 4.5a3.5 3.5 0 0 1 0 6.5M18 14a6 6 0 0 1 3.5 6", tone: "purple", keywords: "users, people, password, sign in, login, profile, picture, child, parent, administrator", ready: true },
  { id: "wifi", group: "connections", label: "Wi-Fi & network", icon: "M5 12.5a10 10 0 0 1 14 0M8 15.5a6 6 0 0 1 8 0M12 19h.01M2 9.5a14 14 0 0 1 20 0", tone: "blue", keywords: "internet, network, hotspot, wireless, ethernet, wired, vpn, proxy, connection, online", ready: true },
  { id: "bluetooth", group: "connections", label: "Bluetooth", icon: "M7 7l10 10-5 4V3l5 4L7 17", tone: "blue", keywords: "pair, wireless, headphones, devices, speaker, earbuds", ready: true },
  { id: "printers", group: "connections", label: "Printers & scanners", icon: "M7 9V3h10v6M6 17H4v-8h16v8h-2M7 14h10v7H7z", tone: "slate", keywords: "print, printing, scan, scanning, paper, ink, document", ready: true },
  { id: "displays", group: "computer", label: "Displays", icon: "M3 5h18v11H3zM8 20h8M12 16v4", tone: "indigo", keywords: "screen, monitor, brightness, resolution, scale, mirror, external, night light, refresh rate", ready: true },
  { id: "sound", group: "computer", label: "Sound", icon: "M4 9h4l5-4v14l-5-4H4zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11", tone: "orange", keywords: "volume, audio, speakers, microphone, mic, output, input, alert, mute", ready: true },
  { id: "power", group: "computer", label: "Power & battery", icon: "M3 8h15v8H3zM21 11v2M6 11h6", tone: "green", keywords: "battery, charging, sleep, suspend, shut down, lid, energy, performance, saver", ready: true },
  { id: "input", group: "computer", label: "Keyboard, mouse & touchpad", icon: "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M7 14h10", tone: "slate", keywords: "keys, shortcuts, typing, pointer, cursor, scroll, trackpad, click, repeat, natural scrolling", ready: true },
  { id: "storage", group: "computer", label: "Storage & Bin", icon: "M3 13l3-8h12l3 8v6H3zM3 13h18M17 16h.01", tone: "slate", keywords: "disk, drive, space, trash, bin, files, cleanup, usb, free up", ready: true },
  { id: "appearance", group: "you", label: "Appearance", icon: "M12 3a9 9 0 1 0 0 18c1.5 0 2-1 2-2s-1-2 0-3 2-1 3-1a4 4 0 0 0 4-4c0-4.5-4-8-9-8zM8 11h.01M10.5 7h.01M15 7.5h.01", tone: "magenta", keywords: "theme, dark mode, light mode, accent, colour, color, wallpaper, background, text size, font, lock screen, desktop", ready: true },
  { id: "notifications", group: "you", label: "Notifications & Focus", icon: "M6 16v-5a6 6 0 0 1 12 0v5l2 2H4zM10 21h4", tone: "amber", keywords: "alerts, banners, do not disturb, quiet, focus, mute, badges", ready: true },
  { id: "accessibility", group: "you", label: "Accessibility", icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7.5h.01M7.5 10l4.5 1 4.5-1M12 11v3l-2 4M12 14l2 4", tone: "blue", keywords: "high contrast, large text, zoom, screen reader, motion, sticky keys, vision, hearing, typing", ready: true },
  { id: "language", group: "you", label: "Language & region", icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3.5 3 14.5 0 18M12 3c-3 3.5-3 14.5 0 18", tone: "teal", keywords: "locale, keyboard layout, input method, translate, formats, numbers, currency, country, rupees", ready: true },
  { id: "time", group: "you", label: "Date & time", icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2", tone: "teal", keywords: "clock, timezone, time zone, 24 hour, calendar, ntp, automatic", ready: true },
  { id: "apps", group: "system", label: "Apps", icon: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z", tone: "indigo", keywords: "default apps, startup, autostart, permissions, camera, microphone, location, programs", ready: true },
  { id: "updates", group: "system", label: "Updates & recovery", icon: "M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5", tone: "green", keywords: "upgrade, software, restore, roll back, rollback, version, backup, reset", ready: true },
  { id: "security", group: "system", label: "Security", icon: "M6 11h12v10H6zM8.5 11V7.5a3.5 3.5 0 0 1 7 0V11", tone: "navy", keywords: "lock, password, firewall, encryption, privacy, passkey, fingerprint, auto lock", ready: true },
  { id: "developers", group: "system", label: "For developers", icon: "M8 8l-4 4 4 4M16 8l4 4-4 4M13.5 6l-3 12", tone: "navy", keywords: "code, ssh, remote login, terminal, tools, programming, command line", ready: true },
  { id: "about", group: "system", label: "About", icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v6M12 7.5h.01", tone: "slate", keywords: "version, device name, memory, ram, processor, cpu, system information, specs, serial", ready: true },
];
