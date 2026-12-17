// Sending a document up in chunks. The bridge takes 64 KB a message, so the
// editor's `Document` JSON goes up in pieces of at most 48 KB of text. The
// message is the piece written out as JSON text again (quotes and newlines
// are escaped, so a piece can double in size), so a piece is cut by its
// escaped size too, and stays well under the cap.
import { appCall } from "../../lib/appbridge";

/** The most a document body may be: the format's own cap. */
export const MAX_BODY_BYTES = 5 * 1024 * 1024;
/** The most text in one chunk (the host refuses more than 48 KB). */
export const CHUNK_TEXT_BYTES = 40_000;
/** The most the draft journal keeps; above it autosave is off, and says so. */
export const MAX_DRAFT_BYTES = 1_000_000;

export const TOO_BIG = "This document is too big to save. The limit is 5 MB of text, so remove some of it or split it into two documents.";

const encoder = new TextEncoder();

export const byteLength = (text: string): number => encoder.encode(text).length;

/** The bytes a code point takes written out inside a JSON string. */
function escapedBytes(cp: number): number {
  if (cp === 0x22 || cp === 0x5c) return 2;
  if (cp < 0x20) return 6;
  if (cp < 0x80) return 1;
  if (cp < 0x800) return 2;
  if (cp >= 0xd800 && cp <= 0xdfff) return 6;
  return cp < 0x10000 ? 3 : 4;
}

const rawBytes = (cp: number): number => (cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4);

/** `text` in pieces that are each at most [`CHUNK_TEXT_BYTES`] as text and as JSON. */
export function splitChunks(text: string): string[] {
  const out: string[] = [];
  let start = 0;
  let escaped = 0;
  let raw = 0;
  let i = 0;
  while (i < text.length) {
    const cp = text.codePointAt(i) ?? 0;
    const width = cp > 0xffff ? 2 : 1;
    const e = escapedBytes(cp);
    const r = rawBytes(cp);
    if (escaped + e > CHUNK_TEXT_BYTES || raw + r > CHUNK_TEXT_BYTES) {
      out.push(text.slice(start, i));
      start = i;
      escaped = 0;
      raw = 0;
    }
    escaped += e;
    raw += r;
    i += width;
  }
  if (start < text.length) out.push(text.slice(start));
  return out;
}

/** The host's refusal to save a document or deck whose file it doesn't know (any more). */
export const CHOOSE_FIRST = "Choose where to save first.";

/**
 * Opens an upload of `text` for the document `doc` names, sends every chunk in order and then makes the
 * closing call (`docs_save_end` or `docs_draft_end`) with the upload's number.
 * Resolves with that call's reply; a refusal arrives as an Error with plain words.
 */
export async function uploadText(doc: number, text: string, finish: (upload: number) => Promise<unknown>): Promise<unknown> {
  const total = byteLength(text);
  if (total > MAX_BODY_BYTES) throw new Error(TOO_BIG);
  const begun = (await appCall({ call: "docs_save_begin", args: { doc, total } })) as { upload: number };
  const chunks = splitChunks(text);
  for (let seq = 0; seq < chunks.length; seq++) {
    await appCall({ call: "docs_save_chunk", args: { doc, upload: begun.upload, seq, text: chunks[seq] ?? "" } });
  }
  return finish(begun.upload);
}
