// What shows instead of any page when the sandbox check fails: no page view
// exists, and the only way on is Firefox.
export function Refused({ onFirefox }: { onFirefox: () => void }) {
  return (
    <div class="br-page br-refused" role="region" aria-labelledby="br-refused-title">
      <div class="br-card">
        <h1 id="br-refused-title">This computer can't run web pages safely.</h1>
        <p>Plutos Browser opens a page only inside a safe space of its own, and it can't make one here. Firefox can still open the web.</p>
        <button type="button" class="br-primary" onClick={onFirefox}>
          Open Firefox
        </button>
      </div>
    </div>
  );
}
