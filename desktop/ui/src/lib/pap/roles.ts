// ARIA role or HTML tag -> AccessKit role name: the one table PAP's web
// provider reads roles from, plus the role sets the tree builder needs.
import type { PapRole } from "./types";

/** ARIA roles (WAI-ARIA 1.2, DPUB, Graphics) to AccessKit's names. */
const ARIA: Record<string, PapRole> = {
  alert: "Alert",
  alertdialog: "AlertDialog",
  application: "Application",
  article: "Article",
  banner: "Banner",
  blockquote: "Blockquote",
  button: "Button",
  caption: "Caption",
  cell: "Cell",
  checkbox: "CheckBox",
  code: "Code",
  columnheader: "ColumnHeader",
  combobox: "ComboBox",
  comment: "Comment",
  complementary: "Complementary",
  contentinfo: "ContentInfo",
  definition: "Definition",
  deletion: "ContentDeletion",
  dialog: "Dialog",
  directory: "List",
  document: "Document",
  emphasis: "Emphasis",
  feed: "Feed",
  figure: "Figure",
  form: "Form",
  generic: "GenericContainer",
  grid: "Grid",
  gridcell: "GridCell",
  group: "Group",
  heading: "Heading",
  img: "Image",
  image: "Image",
  insertion: "ContentInsertion",
  link: "Link",
  list: "List",
  listbox: "ListBox",
  listitem: "ListItem",
  log: "Log",
  main: "Main",
  mark: "Mark",
  marquee: "Marquee",
  math: "Math",
  menu: "Menu",
  menubar: "MenuBar",
  menuitem: "MenuItem",
  menuitemcheckbox: "MenuItemCheckBox",
  menuitemradio: "MenuItemRadio",
  meter: "Meter",
  navigation: "Navigation",
  note: "Note",
  option: "ListBoxOption",
  paragraph: "Paragraph",
  progressbar: "ProgressIndicator",
  radio: "RadioButton",
  radiogroup: "RadioGroup",
  region: "Region",
  row: "Row",
  rowgroup: "RowGroup",
  rowheader: "RowHeader",
  scrollbar: "ScrollBar",
  search: "Search",
  searchbox: "SearchInput",
  separator: "Splitter",
  slider: "Slider",
  spinbutton: "SpinButton",
  status: "Status",
  strong: "Strong",
  suggestion: "Suggestion",
  switch: "Switch",
  tab: "Tab",
  table: "Table",
  tablist: "TabList",
  tabpanel: "TabPanel",
  term: "Term",
  textbox: "TextInput",
  time: "Time",
  timer: "Timer",
  toolbar: "Toolbar",
  tooltip: "Tooltip",
  tree: "Tree",
  treegrid: "TreeGrid",
  treeitem: "TreeItem",
  "graphics-document": "GraphicsDocument",
  "graphics-object": "GraphicsObject",
  "graphics-symbol": "GraphicsSymbol",
  "doc-abstract": "DocAbstract",
  "doc-acknowledgments": "DocAcknowledgements",
  "doc-afterword": "DocAfterword",
  "doc-appendix": "DocAppendix",
  "doc-backlink": "DocBackLink",
  "doc-biblioentry": "DocBiblioEntry",
  "doc-bibliography": "DocBibliography",
  "doc-biblioref": "DocBiblioRef",
  "doc-chapter": "DocChapter",
  "doc-colophon": "DocColophon",
  "doc-conclusion": "DocConclusion",
  "doc-cover": "DocCover",
  "doc-credit": "DocCredit",
  "doc-credits": "DocCredits",
  "doc-dedication": "DocDedication",
  "doc-endnote": "DocEndnote",
  "doc-endnotes": "DocEndnotes",
  "doc-epigraph": "DocEpigraph",
  "doc-epilogue": "DocEpilogue",
  "doc-errata": "DocErrata",
  "doc-example": "DocExample",
  "doc-footnote": "DocFootnote",
  "doc-foreword": "DocForeword",
  "doc-glossary": "DocGlossary",
  "doc-glossref": "DocGlossRef",
  "doc-index": "DocIndex",
  "doc-introduction": "DocIntroduction",
  "doc-noteref": "DocNoteRef",
  "doc-notice": "DocNotice",
  "doc-pagebreak": "DocPageBreak",
  "doc-pagefooter": "DocPageFooter",
  "doc-pageheader": "DocPageHeader",
  "doc-pagelist": "DocPageList",
  "doc-part": "DocPart",
  "doc-preface": "DocPreface",
  "doc-prologue": "DocPrologue",
  "doc-pullquote": "DocPullquote",
  "doc-qna": "DocQna",
  "doc-subtitle": "DocSubtitle",
  "doc-tip": "DocTip",
  "doc-toc": "DocToc",
};

/** Tags whose role doesn't depend on attributes. Inline formatting tags
 * (b, i, span, strong, em…) are absent on purpose: their text belongs to
 * the node around them. */
const TAGS: Record<string, PapRole> = {
  ABBR: "Abbr",
  ARTICLE: "Article",
  ASIDE: "Complementary",
  AUDIO: "Audio",
  BLOCKQUOTE: "Blockquote",
  BUTTON: "Button",
  CANVAS: "Canvas",
  CAPTION: "Caption",
  DATALIST: "ListBox",
  DD: "Definition",
  DEL: "ContentDeletion",
  DETAILS: "Details",
  DFN: "Term",
  DIALOG: "Dialog",
  DL: "DescriptionList",
  DT: "Term",
  EMBED: "EmbeddedObject",
  FIELDSET: "Group",
  FIGCAPTION: "FigureCaption",
  FIGURE: "Figure",
  FOOTER: "Footer",
  FORM: "Form",
  H1: "Heading",
  H2: "Heading",
  H3: "Heading",
  H4: "Heading",
  H5: "Heading",
  H6: "Heading",
  HEADER: "Header",
  IFRAME: "Iframe",
  INS: "ContentInsertion",
  LABEL: "Label",
  LEGEND: "Legend",
  LI: "ListItem",
  MAIN: "Main",
  MATH: "Math",
  MENU: "List",
  METER: "Meter",
  NAV: "Navigation",
  OBJECT: "PluginObject",
  OL: "List",
  OPTGROUP: "Group",
  OUTPUT: "Status",
  P: "Paragraph",
  PROGRESS: "ProgressIndicator",
  RT: "RubyAnnotation",
  RUBY: "Ruby",
  SEARCH: "Search",
  SUMMARY: "DisclosureTriangle",
  TABLE: "Table",
  TBODY: "RowGroup",
  TEXTAREA: "MultilineTextInput",
  TFOOT: "RowGroup",
  THEAD: "RowGroup",
  TR: "Row",
  UL: "List",
  // A video is pixels the page doesn't name: a canvas (Task 34).
  VIDEO: "Canvas",
};

const INPUTS: Record<string, PapRole> = {
  button: "Button",
  checkbox: "CheckBox",
  color: "ColorWell",
  date: "DateInput",
  "datetime-local": "DateTimeInput",
  email: "EmailInput",
  file: "Button",
  image: "Button",
  month: "MonthInput",
  number: "NumberInput",
  password: "PasswordInput",
  radio: "RadioButton",
  range: "Slider",
  reset: "Button",
  search: "SearchInput",
  submit: "Button",
  tel: "PhoneNumberInput",
  text: "TextInput",
  time: "TimeInput",
  url: "UrlInput",
  week: "WeekInput",
};

export interface RoleInfo {
  role: PapRole;
  /** The ARIA role string when it has no AccessKit name. */
  raw?: string;
  /** Set by a role attribute (an unknown one included). */
  explicit: boolean;
  /** role="none" / "presentation", or an image with alt="". */
  presentational: boolean;
}

/** Longest raw role string sent. */
const RAW_MAX = 64;

/** Marks an element whose pixels are its content (a slide, a game board):
 * a canvas node, whatever its role, and nothing inside it is read. */
export const CANVAS_ATTR = "data-pap-canvas";

/** The element's role: a canvas if the app marks it one, else its first
 * known ARIA role, else its tag's. */
export function roleOf(el: Element): RoleInfo {
  if (el.hasAttribute(CANVAS_ATTR)) return { role: "Canvas", explicit: true, presentational: false };
  const attr = el.getAttribute("role");
  if (attr !== null && attr.trim() !== "") {
    for (const token of attr.trim().toLowerCase().split(/\s+/)) {
      if (token === "none" || token === "presentation") {
        return { role: implicitRole(el), explicit: false, presentational: true };
      }
      const role = ARIA[token];
      if (role) return { role: refine(el, role), explicit: true, presentational: false };
    }
    return { role: "Unknown", raw: attr.trim().slice(0, RAW_MAX), explicit: true, presentational: false };
  }
  if (el.tagName === "IMG" && el.getAttribute("alt") === "") {
    return { role: "Image", explicit: false, presentational: true };
  }
  return { role: implicitRole(el), explicit: false, presentational: false };
}

/** ARIA roles that read attributes too: a multi-line textbox. */
function refine(el: Element, role: PapRole): PapRole {
  if (role === "TextInput" && el.getAttribute("aria-multiline") === "true") return "MultilineTextInput";
  return role;
}

function implicitRole(el: Element): PapRole {
  const tag = el.tagName;
  switch (tag) {
    case "A":
    case "AREA":
      return el.hasAttribute("href") ? "Link" : "GenericContainer";
    case "IMG":
      return "Image";
    case "INPUT":
      return INPUTS[((el as HTMLInputElement).type || "text").toLowerCase()] ?? "TextInput";
    case "SELECT": {
      const s = el as HTMLSelectElement;
      return s.multiple || s.size > 1 ? "ListBox" : "ComboBox";
    }
    case "OPTION": {
      const select = el.closest("select");
      return select && !select.multiple && select.size <= 1 ? "MenuListOption" : "ListBoxOption";
    }
    case "TD":
      return el.closest("table")?.getAttribute("role") === "grid" ? "GridCell" : "Cell";
    case "TH":
      return el.getAttribute("scope") === "row" ? "RowHeader" : "ColumnHeader";
    case "svg":
      return "SvgRoot";
    case "SECTION":
      // A section with a name is a region (HTML-AAM).
      return el.hasAttribute("aria-label") || el.hasAttribute("aria-labelledby") ? "Region" : "Section";
  }
  if (isEditableRoot(el)) return "MultilineTextInput";
  return TAGS[tag] ?? "GenericContainer";
}

/** The top of a contenteditable region (ProseMirror's editor element). */
export function isEditableRoot(el: Element): boolean {
  return el instanceof HTMLElement && el.isContentEditable && !(el.parentElement?.isContentEditable ?? false);
}

/** Roles that take their name from their content when nothing labels them. */
export const NAME_FROM_CONTENT: ReadonlySet<PapRole> = new Set<PapRole>([
  "Button",
  "DefaultButton",
  "Caption",
  "Cell",
  "CheckBox",
  "ColumnHeader",
  "Definition",
  "DisclosureTriangle",
  "FigureCaption",
  "GridCell",
  "Heading",
  "Label",
  "Legend",
  "Link",
  "ListBoxOption",
  "ListItem",
  "MenuItem",
  "MenuItemCheckBox",
  "MenuItemRadio",
  "MenuListOption",
  "Paragraph",
  "RadioButton",
  "Row",
  "RowHeader",
  "Switch",
  "Tab",
  "Term",
  "Tooltip",
  "TreeItem",
]);

/** Roles whose element is one node: its descendants are not walked. */
export const LEAF: ReadonlySet<PapRole> = new Set<PapRole>([
  "Button",
  "DefaultButton",
  "Canvas",
  "CheckBox",
  "ColorWell",
  "ComboBox",
  "DateInput",
  "DateTimeInput",
  "EmailInput",
  "Iframe",
  "Image",
  "Meter",
  "MenuItemCheckBox",
  "MenuItemRadio",
  "MonthInput",
  "MultilineTextInput",
  "NumberInput",
  "PasswordInput",
  "PhoneNumberInput",
  "ProgressIndicator",
  "RadioButton",
  "ScrollBar",
  "SearchInput",
  "Slider",
  "Splitter",
  "SvgRoot",
  "Switch",
  "TextInput",
  "TimeInput",
  "UrlInput",
  "Video",
  "Audio",
  "WeekInput",
]);

/** Roles whose value is text the student types (text deltas, set_value). */
export const TEXT_ENTRY: ReadonlySet<PapRole> = new Set<PapRole>([
  "TextInput",
  "MultilineTextInput",
  "SearchInput",
  "EmailInput",
  "NumberInput",
  "PasswordInput",
  "PhoneNumberInput",
  "UrlInput",
  "DateInput",
  "DateTimeInput",
  "MonthInput",
  "TimeInput",
  "WeekInput",
  "EditableComboBox",
]);

/** Containers sent viewport-only past `viewportRows` rows, and the role of
 * their rows. */
export const VIEWPORT_ROWS: Partial<Record<PapRole, ReadonlySet<PapRole>>> = {
  Grid: new Set<PapRole>(["Row"]),
  Table: new Set<PapRole>(["Row"]),
  TreeGrid: new Set<PapRole>(["Row"]),
  ListBox: new Set<PapRole>(["ListBoxOption"]),
  List: new Set<PapRole>(["ListItem"]),
  Tree: new Set<PapRole>(["TreeItem"]),
};

/** Roles a press acts on. */
export const PRESSABLE: ReadonlySet<PapRole> = new Set<PapRole>([
  "Button",
  "DefaultButton",
  "CheckBox",
  "ColorWell",
  "ComboBox",
  "DisclosureTriangle",
  "Link",
  "ListBoxOption",
  "MenuItem",
  "MenuItemCheckBox",
  "MenuItemRadio",
  "MenuListOption",
  "RadioButton",
  "Switch",
  "Tab",
  "TreeItem",
]);

/** Roles a select acts on. */
export const SELECTABLE: ReadonlySet<PapRole> = new Set<PapRole>([
  "ListBoxOption",
  "MenuListOption",
  "Tab",
  "TreeItem",
]);
