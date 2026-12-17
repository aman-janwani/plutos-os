// Plutos Browser's menu. Task 45d owns this file; this is Task 45j's stub,
// with only 45j's item: "Open in Firefox", always in the menu. 45d's menu
// lists it, and its onSelect sends the same call as the known-sites bar's
// button (the host then hands Firefox the front tab's address alone).
import type { MenuItem } from "../../lib/components/Menu";
import { OPEN_IN_FIREFOX } from "./CompatBar";

export function openInFirefoxItem(onSelect: () => void): MenuItem {
  return { label: OPEN_IN_FIREFOX, onSelect };
}
