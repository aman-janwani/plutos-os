// The formula bar: the selected cell's name and what the person typed in it
// (`input`, never the shown value). Enter keeps it, Escape puts it back. A
// message under it (an unsupported function, a formula that can't be used)
// is plain words and the text stays where it is, so nothing typed is lost.
import { cellRef } from "./types";

interface Props {
  row: number;
  col: number;
  value: string;
  editing: boolean;
  /** Another workbook is on its way here: nothing can be typed in this one. */
  locked: boolean;
  message: string | null;
  inputRef: { current: HTMLInputElement | null };
  onChange(value: string): void;
  onCommit(): void;
  onCancel(): void;
  /** Tab or Shift+Tab out of the bar: keep the text and move. */
  onMove(dRow: number, dCol: number): void;
}

export function FormulaBar(p: Props) {
  return (
    <div class="formula-bar" role="group" aria-label="Formula bar">
      <span class="name-box" data-part="name-box">
        {cellRef(p.row, p.col)}
      </span>
      <span class="fx" aria-hidden="true">
        fx
      </span>
      <input
        ref={(el) => {
          p.inputRef.current = el;
        }}
        type="text"
        class="formula-input"
        aria-label="Formula"
        aria-invalid={p.message ? "true" : undefined}
        aria-describedby={p.message ? "formula-message" : undefined}
        spellcheck={false}
        autocomplete="off"
        value={p.value}
        readOnly={p.locked}
        onInput={(e) => p.onChange((e.target as HTMLInputElement).value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            p.onCommit();
          } else if (e.key === "Escape") {
            e.preventDefault();
            p.onCancel();
          } else if (e.key === "Tab") {
            e.preventDefault();
            p.onMove(0, e.shiftKey ? -1 : 1);
          }
        }}
      />
      {p.message && (
        <span id="formula-message" class="formula-message" role="alert">
          {p.message}
        </span>
      )}
    </div>
  );
}
