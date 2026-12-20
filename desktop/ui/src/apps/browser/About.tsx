// About Plutos Browser, in the popover over the page. It credits what the browser ships that
// others made: the tracker list, EasyPrivacy (ADR-0037; its licence asks that its authors are
// named), and Reader view's Readability. The full notices are in
// /usr/share/doc/pikko-apps/THIRD-PARTY-NOTICES.txt.
import "./tools.css";

export function About() {
  return (
    <section class="bt-list bt-about" aria-label="About Plutos Browser">
      <header class="bt-list-head">
        <h1 class="bt-title">Plutos Browser</h1>
      </header>
      <p>Plutos's own web browser, on Ubuntu's WebKitGTK, with every site kept in its sandbox.</p>
      <p>
        Trackers are blocked with EasyPrivacy, by The EasyList authors (easylist.to), used under the Creative
        Commons Attribution-ShareAlike 3.0 licence. It is also available under the GNU General Public License,
        version 3 or later.
      </p>
      <p>Reader view uses Readability, by Mozilla, under the Apache License 2.0.</p>
      <p class="bt-sub">The full notices are in /usr/share/doc/pikko-apps/THIRD-PARTY-NOTICES.txt.</p>
    </section>
  );
}
