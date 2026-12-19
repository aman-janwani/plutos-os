// Office's words in the student's language (English and Tamil): the names of
// the controls the agent knows by key (data-pap-key) and the labels of the
// app verbs, so a key stays the same in every language while what it is
// called follows the UI. The language is the page's (WebKit takes it from
// the session's locale); anything not Tamil is English.
//
// Only these words are translated so far; the rest of Office is English.

export type Lang = "en" | "ta";

const EN = {
  save: "Save",
  undo: "Undo",
  redo: "Redo",
  bold: "Bold",
  italic: "Italic",
  export: "Export",
  exportWord: "Export Word",
  exportExcel: "Export Excel",
  exportPowerPoint: "Export PowerPoint",
  exportPdf: "Export PDF",
  closeTab: "Close tab",
  /** `{n}` is the slide's number, `{title}` its title. */
  slide: "Slide {n}: {title}",
  emptySlide: "empty",
  verbDocExportPdf: "Export the document as PDF",
  verbDocInsertText: "Insert text in the document",
  verbDocSetStyle: "Set the paragraph style",
  verbSheetInsertRow: "Insert a row",
  verbSheetSetCell: "Set a cell",
  verbSheetExportPdf: "Export the workbook as PDF",
  verbSlidesAddSlide: "Add a slide",
  verbSlidesExportPdf: "Export the deck as PDF",
  verbUndo: "Undo a change",
} as const;

export type WordKey = keyof typeof EN;

const TA: Record<WordKey, string> = {
  save: "சேமி",
  undo: "செயல்தவிர்",
  redo: "மீண்டும் செய்",
  bold: "தடிமன்",
  italic: "சாய்வு",
  export: "ஏற்றுமதி",
  exportWord: "Word ஆக ஏற்றுமதி செய்",
  exportExcel: "Excel ஆக ஏற்றுமதி செய்",
  exportPowerPoint: "PowerPoint ஆக ஏற்றுமதி செய்",
  exportPdf: "PDF ஆக ஏற்றுமதி செய்",
  closeTab: "தாவலை மூடு",
  slide: "ஸ்லைடு {n}: {title}",
  emptySlide: "காலி",
  verbDocExportPdf: "ஆவணத்தை PDF ஆக ஏற்றுமதி செய்",
  verbDocInsertText: "ஆவணத்தில் உரையைச் செருகு",
  verbDocSetStyle: "பத்தி பாணியை அமை",
  verbSheetInsertRow: "ஒரு வரிசையைச் செருகு",
  verbSheetSetCell: "ஒரு கலத்தை அமை",
  verbSheetExportPdf: "பணிப்புத்தகத்தை PDF ஆக ஏற்றுமதி செய்",
  verbSlidesAddSlide: "ஒரு ஸ்லைடைச் சேர்",
  verbSlidesExportPdf: "ஸ்லைடுகளை PDF ஆக ஏற்றுமதி செய்",
  verbUndo: "ஒரு மாற்றத்தைச் செயல்தவிர்",
};

/** The page's language: Tamil when the UI's first language is, else English. */
export function lang(): Lang {
  const first = (navigator.languages?.[0] ?? navigator.language ?? "").toLowerCase();
  return first === "ta" || first.startsWith("ta-") ? "ta" : "en";
}

/** `key`'s words in the page's language, `{name}` parts filled from `fill`. */
export function word(key: WordKey, fill: Record<string, string | number> = {}): string {
  const s = lang() === "ta" ? TA[key] : EN[key];
  return s.replace(/\{(\w+)\}/g, (all, name: string) => (name in fill ? String(fill[name]) : all));
}
