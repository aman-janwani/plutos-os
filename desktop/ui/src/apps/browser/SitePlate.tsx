// What stands in the address bar's place in a ready-made web app's window
// (pikko-browser --web-app): the app's name, the lock, and the site the page
// on screen really is. The name comes from the shipped list and the site from
// the browser's own record of the page, never from the page, so a page can't
// pass as another one. There is nothing to type here.
import type { TabView } from "../../gen/apps/TabView";
import type { WebAppView } from "../../gen/apps/WebAppView";
import { SecurityBadge, SignInKey } from "./AddressBar";

/** The host of an address, or "" when it has none. */
export function siteOf(url: string): string {
  try {
    return url ? new URL(url).host : "";
  } catch {
    return "";
  }
}

export function SitePlate({ app, tab, keyOffered }: { app: WebAppView; tab: TabView | null; keyOffered: boolean }) {
  const site = tab ? siteOf(tab.url) : "";
  return (
    <div class="br-plate">
      <span class="br-plate-name">{app.name}</span>
      {tab && site ? (
        <span class="br-plate-site" role="group" aria-label="Site">
          <SecurityBadge security={tab.security} />
          <span class="br-plate-host">
            <bdi dir="ltr">{site}</bdi>
          </span>
        </span>
      ) : null}
      {keyOffered ? <SignInKey /> : null}
    </div>
  );
}
