// The bar's list: the jobs when the field is empty (drawing 1), and the
// files found and the "Ask Plutos" row as you type (drawing 2). One listbox
// the field points into with aria-activedescendant; the rows never take the
// keyboard. Names, folders and the typed words are text in <bdi>, so markup
// stays text and a right-to-left mark in a name can't turn the row around.
import type { ComponentChildren } from "preact";
import type { Where } from "../../gen/mac/Where";
import { PLACE_WORDS, tileLetter, visible, type Row } from "./state";

export const rowId = (i: number) => `row-${i}`;

interface ListProps {
  rows: Row[];
  /** The chosen row's index, or -1. */
  index: number;
  onPick(i: number, inFinder: boolean): void;
  onHover(i: number): void;
}

/** The place an answer comes from: "on this Mac" or "cloud". */
export function PlaceTag({ place }: { place: Where }) {
  return <span class={`tag ${place}`}>{PLACE_WORDS[place]}</span>;
}

function Tile({ letter, tone }: { letter: string; tone: string }) {
  // The letter is drawn by CSS (attr()), so it is not part of the row's name.
  return <span class={`tile ${tone}`} data-letter={letter} aria-hidden="true" />;
}

function RowBody({ row }: { row: Row }) {
  switch (row.kind) {
    case "job":
      return (
        <>
          <Tile letter={row.job.letter} tone={row.job.tone} />
          <span class="label">{row.job.label}</span>
          <span class="hint" data-hint="↩" aria-hidden="true" />
        </>
      );
    case "file":
      return (
        <>
          <Tile letter={tileLetter(row.file.name)} tone="plain" />
          <bdi class="name">{visible(row.file.name)}</bdi>
          <bdi class="folder">{visible(row.file.folder)}</bdi>
          <span class="hint" data-hint="↩ Open" aria-hidden="true" />
        </>
      );
    case "ask":
      return (
        <>
          <Tile letter="P" tone="haze" />
          <span class="label">
            Ask Plutos: “<bdi class="words">{row.text}</bdi>”
          </span>
          <PlaceTag place={row.place} />
        </>
      );
    case "write":
      return (
        <>
          <Tile letter="W" tone="coral" />
          <span class="label">
            Write a document: “<bdi class="words">{row.text}</bdi>”
          </span>
          {row.place && <PlaceTag place={row.place} />}
        </>
      );
  }
}

function Group({ id, title, children }: { id: string; title: string; children: ComponentChildren }) {
  return (
    <div class="group" role="group" aria-labelledby={`group-${id}`}>
      <div class="group-title" id={`group-${id}`} role="presentation">
        {title}
      </div>
      {children}
    </div>
  );
}

/** The rows of a listbox, each an option. */
function Options({ rows, from, index, onPick, onHover }: ListProps & { from: number }) {
  return (
    <>
      {rows.map((row, k) => {
        const i = from + k;
        const on = i === index;
        return (
          <div
            key={row.key}
            id={rowId(i)}
            class={`option ${row.kind}`}
            role="option"
            aria-selected={on ? "true" : "false"}
            // Keep the keyboard in the field while a row is clicked.
            onPointerDown={(e) => e.preventDefault()}
            onPointerMove={() => {
              if (!on) onHover(i);
            }}
            onClick={(e) => onPick(i, e.metaKey)}
          >
            <RowBody row={row} />
          </div>
        );
      })}
    </>
  );
}

/** The jobs of the empty bar. */
export function Jobs(props: ListProps) {
  return (
    <>
      <div class="heading" id="jobs-title">
        Try one of these
      </div>
      <div class="list" id="rows" role="listbox" aria-labelledby="jobs-title">
        <Options {...props} from={0} />
      </div>
    </>
  );
}

/** What was found for the typed words, and what else could be asked. */
export function Results({ rows, message, ...rest }: ListProps & { message: string }) {
  const files = rows.filter((r) => r.kind === "file");
  const others = rows.filter((r) => r.kind !== "file");
  return (
    <>
      {message !== "" && files.length === 0 && (
        <>
          <div class="heading">Files</div>
          <p class="message">{message}</p>
        </>
      )}
      {rows.length > 0 && (
        <div class="list" id="rows" role="listbox" aria-label="Results">
          {files.length > 0 && (
            <Group id="files" title="Files">
              <Options {...rest} rows={files} from={0} />
            </Group>
          )}
          {others.length > 0 &&
            (others[0]!.kind === "write" ? (
              // What to write: the one row, nothing to tell apart.
              <Options {...rest} rows={others} from={files.length} />
            ) : (
              <Group id="ask" title="Or ask">
                <Options {...rest} rows={others} from={files.length} />
              </Group>
            ))}
        </div>
      )}
    </>
  );
}
