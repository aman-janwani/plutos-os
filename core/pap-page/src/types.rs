//! The page contract: the JSON frames a page's provider
//! (`desktop/ui/src/lib/pap`) sends its host, the invoke results it answers
//! with, and the events the host sends it.
//!
//! These are the Rust twins of `desktop/ui/src/lib/pap/types.ts` (F13), field
//! for field; ts-rs generates them into `desktop/ui/src/gen/apps/` and
//! types.ts re-exports them. Every host of pages checks a frame with these
//! types and [`check_frame`] before [`crate::encode`] turns it into PAP.
//!
//! A page is untrusted. Here a frame is held to PAP's shape and limits:
//! unknown fields are refused, a frame has at most `MAX_PART_NODES` nodes,
//! every string at most `MAX_STRING_BYTES` (the string table's limit), and
//! every id is at most [`MAX_PAGE_ID`], so a host can put a source number
//! above it (Office's tabs) and an id always fits a JS number.
//!
//! Two exceptions to the bridge's "integers only" rule, both the proto's: a
//! node's number value and a param's number are `f64`. The invoke deadline
//! is a u64 sent as a decimal string, never a JS number (2^53).

use std::collections::BTreeMap;

use pap_schema::{MAX_PART_BYTES, MAX_PART_NODES, MAX_STRING_BYTES};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::PageError;

/// The most a `pap_frame` message may be as JSON: a full part and room for
/// the envelope. On the app bridge it is the only call besides a made app's
/// `made_data_set` allowed over `MAX_MESSAGE_BYTES`.
pub const MAX_PAP_MESSAGE_BYTES: usize = MAX_PART_BYTES + 4 * 1024;

/// The largest node id a page may use. Pages count from 1, so they never get
/// near it; the 16 bits above it are the host's, for the source a node came
/// from (Office's tabs).
pub const MAX_PAGE_ID: u64 = (1 << 48) - 1;

/// The largest invoke request id: what a JS number holds exactly.
pub const MAX_PAP_REQUEST_ID: u64 = (1 << 53) - 1;

/// The longest message in an invoke result the host sends on, in bytes; a
/// longer one is cut short there (never refused: the helper would wait for a
/// result that never comes).
pub const MAX_PAP_RESULT_MESSAGE_BYTES: usize = 2_048;

/// The most open documents one snapshot may name.
pub const MAX_PAP_DOCUMENTS: usize = 64;

/// AccessKit's role names with PAP's numbers (`Role` in pap-v1.proto). A page
/// never sends `Desktop`, the helper's merged root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[repr(i32)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapRole {
    Unknown = 0,
    TextRun = 1,
    Cell = 2,
    Label = 3,
    Image = 4,
    Link = 5,
    Row = 6,
    ListItem = 7,
    ListMarker = 8,
    TreeItem = 9,
    ListBoxOption = 10,
    MenuItem = 11,
    MenuListOption = 12,
    Paragraph = 13,
    GenericContainer = 14,
    CheckBox = 15,
    RadioButton = 16,
    TextInput = 17,
    Button = 18,
    DefaultButton = 19,
    Pane = 20,
    RowHeader = 21,
    ColumnHeader = 22,
    RowGroup = 23,
    List = 24,
    Table = 25,
    LayoutTableCell = 26,
    LayoutTableRow = 27,
    LayoutTable = 28,
    Switch = 29,
    Menu = 30,
    MultilineTextInput = 31,
    SearchInput = 32,
    DateInput = 33,
    DateTimeInput = 34,
    WeekInput = 35,
    MonthInput = 36,
    TimeInput = 37,
    EmailInput = 38,
    NumberInput = 39,
    PasswordInput = 40,
    PhoneNumberInput = 41,
    UrlInput = 42,
    Abbr = 43,
    Alert = 44,
    AlertDialog = 45,
    Application = 46,
    Article = 47,
    Audio = 48,
    Banner = 49,
    Blockquote = 50,
    Canvas = 51,
    Caption = 52,
    Caret = 53,
    Code = 54,
    ColorWell = 55,
    ComboBox = 56,
    EditableComboBox = 57,
    Complementary = 58,
    Comment = 59,
    ContentDeletion = 60,
    ContentInsertion = 61,
    ContentInfo = 62,
    Definition = 63,
    DescriptionList = 64,
    Details = 65,
    Dialog = 66,
    DisclosureTriangle = 67,
    Document = 68,
    EmbeddedObject = 69,
    Emphasis = 70,
    Feed = 71,
    FigureCaption = 72,
    Figure = 73,
    Footer = 74,
    Form = 75,
    Grid = 76,
    GridCell = 77,
    Group = 78,
    Header = 79,
    Heading = 80,
    Iframe = 81,
    IframePresentational = 82,
    ImeCandidate = 83,
    Keyboard = 84,
    Legend = 85,
    LineBreak = 86,
    ListBox = 87,
    Log = 88,
    Main = 89,
    Mark = 90,
    Marquee = 91,
    Math = 92,
    MenuBar = 93,
    MenuItemCheckBox = 94,
    MenuItemRadio = 95,
    MenuListPopup = 96,
    Meter = 97,
    Navigation = 98,
    Note = 99,
    PluginObject = 100,
    ProgressIndicator = 101,
    RadioGroup = 102,
    Region = 103,
    RootWebArea = 104,
    Ruby = 105,
    RubyAnnotation = 106,
    ScrollBar = 107,
    ScrollView = 108,
    Search = 109,
    Section = 110,
    SectionFooter = 111,
    SectionHeader = 112,
    Slider = 113,
    SpinButton = 114,
    Splitter = 115,
    Status = 116,
    Strong = 117,
    Suggestion = 118,
    SvgRoot = 119,
    Tab = 120,
    TabList = 121,
    TabPanel = 122,
    Term = 123,
    Time = 124,
    Timer = 125,
    TitleBar = 126,
    Toolbar = 127,
    Tooltip = 128,
    Tree = 129,
    TreeGrid = 130,
    Video = 131,
    WebView = 132,
    Window = 133,
    PdfActionableHighlight = 134,
    PdfRoot = 135,
    GraphicsDocument = 136,
    GraphicsObject = 137,
    GraphicsSymbol = 138,
    DocAbstract = 139,
    DocAcknowledgements = 140,
    DocAfterword = 141,
    DocAppendix = 142,
    DocBackLink = 143,
    DocBiblioEntry = 144,
    DocBibliography = 145,
    DocBiblioRef = 146,
    DocChapter = 147,
    DocColophon = 148,
    DocConclusion = 149,
    DocCover = 150,
    DocCredit = 151,
    DocCredits = 152,
    DocDedication = 153,
    DocEndnote = 154,
    DocEndnotes = 155,
    DocEpigraph = 156,
    DocEpilogue = 157,
    DocErrata = 158,
    DocExample = 159,
    DocFootnote = 160,
    DocForeword = 161,
    DocGlossary = 162,
    DocGlossRef = 163,
    DocIndex = 164,
    DocIntroduction = 165,
    DocNoteRef = 166,
    DocNotice = 167,
    DocPageBreak = 168,
    DocPageFooter = 169,
    DocPageHeader = 170,
    DocPageList = 171,
    DocPart = 172,
    DocPreface = 173,
    DocPrologue = 174,
    DocPullquote = 175,
    DocQna = 176,
    DocSubtitle = 177,
    DocTip = 178,
    DocToc = 179,
    ListGrid = 180,
    Terminal = 181,
    Desktop = 1000,
}

impl PapRole {
    /// Every role, in the proto's order.
    pub const ALL: [PapRole; 183] = [
        PapRole::Unknown,
        PapRole::TextRun,
        PapRole::Cell,
        PapRole::Label,
        PapRole::Image,
        PapRole::Link,
        PapRole::Row,
        PapRole::ListItem,
        PapRole::ListMarker,
        PapRole::TreeItem,
        PapRole::ListBoxOption,
        PapRole::MenuItem,
        PapRole::MenuListOption,
        PapRole::Paragraph,
        PapRole::GenericContainer,
        PapRole::CheckBox,
        PapRole::RadioButton,
        PapRole::TextInput,
        PapRole::Button,
        PapRole::DefaultButton,
        PapRole::Pane,
        PapRole::RowHeader,
        PapRole::ColumnHeader,
        PapRole::RowGroup,
        PapRole::List,
        PapRole::Table,
        PapRole::LayoutTableCell,
        PapRole::LayoutTableRow,
        PapRole::LayoutTable,
        PapRole::Switch,
        PapRole::Menu,
        PapRole::MultilineTextInput,
        PapRole::SearchInput,
        PapRole::DateInput,
        PapRole::DateTimeInput,
        PapRole::WeekInput,
        PapRole::MonthInput,
        PapRole::TimeInput,
        PapRole::EmailInput,
        PapRole::NumberInput,
        PapRole::PasswordInput,
        PapRole::PhoneNumberInput,
        PapRole::UrlInput,
        PapRole::Abbr,
        PapRole::Alert,
        PapRole::AlertDialog,
        PapRole::Application,
        PapRole::Article,
        PapRole::Audio,
        PapRole::Banner,
        PapRole::Blockquote,
        PapRole::Canvas,
        PapRole::Caption,
        PapRole::Caret,
        PapRole::Code,
        PapRole::ColorWell,
        PapRole::ComboBox,
        PapRole::EditableComboBox,
        PapRole::Complementary,
        PapRole::Comment,
        PapRole::ContentDeletion,
        PapRole::ContentInsertion,
        PapRole::ContentInfo,
        PapRole::Definition,
        PapRole::DescriptionList,
        PapRole::Details,
        PapRole::Dialog,
        PapRole::DisclosureTriangle,
        PapRole::Document,
        PapRole::EmbeddedObject,
        PapRole::Emphasis,
        PapRole::Feed,
        PapRole::FigureCaption,
        PapRole::Figure,
        PapRole::Footer,
        PapRole::Form,
        PapRole::Grid,
        PapRole::GridCell,
        PapRole::Group,
        PapRole::Header,
        PapRole::Heading,
        PapRole::Iframe,
        PapRole::IframePresentational,
        PapRole::ImeCandidate,
        PapRole::Keyboard,
        PapRole::Legend,
        PapRole::LineBreak,
        PapRole::ListBox,
        PapRole::Log,
        PapRole::Main,
        PapRole::Mark,
        PapRole::Marquee,
        PapRole::Math,
        PapRole::MenuBar,
        PapRole::MenuItemCheckBox,
        PapRole::MenuItemRadio,
        PapRole::MenuListPopup,
        PapRole::Meter,
        PapRole::Navigation,
        PapRole::Note,
        PapRole::PluginObject,
        PapRole::ProgressIndicator,
        PapRole::RadioGroup,
        PapRole::Region,
        PapRole::RootWebArea,
        PapRole::Ruby,
        PapRole::RubyAnnotation,
        PapRole::ScrollBar,
        PapRole::ScrollView,
        PapRole::Search,
        PapRole::Section,
        PapRole::SectionFooter,
        PapRole::SectionHeader,
        PapRole::Slider,
        PapRole::SpinButton,
        PapRole::Splitter,
        PapRole::Status,
        PapRole::Strong,
        PapRole::Suggestion,
        PapRole::SvgRoot,
        PapRole::Tab,
        PapRole::TabList,
        PapRole::TabPanel,
        PapRole::Term,
        PapRole::Time,
        PapRole::Timer,
        PapRole::TitleBar,
        PapRole::Toolbar,
        PapRole::Tooltip,
        PapRole::Tree,
        PapRole::TreeGrid,
        PapRole::Video,
        PapRole::WebView,
        PapRole::Window,
        PapRole::PdfActionableHighlight,
        PapRole::PdfRoot,
        PapRole::GraphicsDocument,
        PapRole::GraphicsObject,
        PapRole::GraphicsSymbol,
        PapRole::DocAbstract,
        PapRole::DocAcknowledgements,
        PapRole::DocAfterword,
        PapRole::DocAppendix,
        PapRole::DocBackLink,
        PapRole::DocBiblioEntry,
        PapRole::DocBibliography,
        PapRole::DocBiblioRef,
        PapRole::DocChapter,
        PapRole::DocColophon,
        PapRole::DocConclusion,
        PapRole::DocCover,
        PapRole::DocCredit,
        PapRole::DocCredits,
        PapRole::DocDedication,
        PapRole::DocEndnote,
        PapRole::DocEndnotes,
        PapRole::DocEpigraph,
        PapRole::DocEpilogue,
        PapRole::DocErrata,
        PapRole::DocExample,
        PapRole::DocFootnote,
        PapRole::DocForeword,
        PapRole::DocGlossary,
        PapRole::DocGlossRef,
        PapRole::DocIndex,
        PapRole::DocIntroduction,
        PapRole::DocNoteRef,
        PapRole::DocNotice,
        PapRole::DocPageBreak,
        PapRole::DocPageFooter,
        PapRole::DocPageHeader,
        PapRole::DocPageList,
        PapRole::DocPart,
        PapRole::DocPreface,
        PapRole::DocPrologue,
        PapRole::DocPullquote,
        PapRole::DocQna,
        PapRole::DocSubtitle,
        PapRole::DocTip,
        PapRole::DocToc,
        PapRole::ListGrid,
        PapRole::Terminal,
        PapRole::Desktop,
    ];

    /// The proto's number for this role (`pb::Role as i32`).
    pub fn number(self) -> i32 {
        self as i32
    }
}

/// A node's value: text or a number, at most one set. `{}` (in a diff)
/// means the node has no value now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapValueJson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub number: Option<f64>,
}

/// Layout points (CSS px, whatever the screen's scale) relative to the
/// surface's top-left corner: the same unit as the host's own rects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapRelationKind {
    LabelledBy,
    Controls,
    ErrorMessage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapRelationJson {
    pub kind: PapRelationKind,
    #[ts(type = "Array<number>")]
    pub targets: Vec<u64>,
}

/// Caret and selection of a text value, in code points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapTextInfoJson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub caret: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection_start: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line_starts: Option<Vec<u32>>,
}

/// One node. In a snapshot it has every field not at its default; in a diff
/// it is an upsert: the id plus the fields that changed (a field back at its
/// default is sent as "", 0, [] or {}).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapPageNode {
    #[ts(type = "number")]
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<PapRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub description: Option<String>,
    /// Never sent on a secure node; the host drops it if it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub value: Option<PapValueJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub states: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bounds: Option<PapRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Array<number>")]
    pub children: Option<Vec<u64>>,
    /// Action indices: the standard verbs 1-9, app verbs 100 and up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actions: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub relations: Option<Vec<PapRelationJson>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<PapTextInfoJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub row_count: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapParamKind {
    String,
    Number,
    Boolean,
    OneOf,
    FileToken,
}

/// One parameter of an app verb. There is no path kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct ParamSpecView {
    pub name: String,
    pub kind: PapParamKind,
    /// For "one_of" only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub choices: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapRisk {
    Read,
    Change,
    Send,
    Delete,
    Spend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapUndoKind {
    App,
    Files,
    None,
}

/// One action the page offers (the proto's `ActionDescriptor`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct VerbDescriptorView {
    /// 1-9 for a standard verb, 100 and up for an app verb.
    pub index: u32,
    pub id: String,
    pub label: String,
    pub params: Vec<ParamSpecView>,
    pub risk: PapRisk,
    pub undo: PapUndoKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shortcut: Option<String>,
}

/// A snapshot part. `more` is true on every part but the last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapSnapshotFrame {
    /// The page's own frame number, from 1.
    #[ts(type = "number")]
    pub seq: u64,
    #[ts(type = "number")]
    pub root: u64,
    pub nodes: Vec<PapPageNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub focus: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actions: Option<Vec<VerbDescriptorView>>,
    pub more: bool,
    /// File tokens of the documents open in the page; the host turns them
    /// into paths and drops any it did not issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub documents: Option<Vec<String>>,
}

/// One change, or one frame of a change split with `more: true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapDiffFrame {
    #[ts(type = "number")]
    pub seq: u64,
    pub upserts: Vec<PapPageNode>,
    #[ts(type = "Array<number>")]
    pub removed: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub focus: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actions: Option<Vec<VerbDescriptorView>>,
    pub more: bool,
}

/// Delete `deleteLen` code points at `start`, then insert `insert` there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapTextDeltaFrame {
    #[ts(type = "number")]
    pub seq: u64,
    #[ts(type = "number")]
    pub node: u64,
    pub start: u32,
    pub delete_len: u32,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapSettleFrame {
    #[ts(type = "number")]
    pub seq: u64,
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapActivatedFrame {
    #[ts(type = "number")]
    pub seq: u64,
    #[ts(type = "number")]
    pub node: u64,
    pub by_user: bool,
}

/// One frame from a page, tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapPageFrame {
    Snapshot(PapSnapshotFrame),
    Diff(PapDiffFrame),
    TextDelta(PapTextDeltaFrame),
    Settle(PapSettleFrame),
    Activated(PapActivatedFrame),
}

impl PapPageFrame {
    /// The page's own number for this frame.
    pub fn seq(&self) -> u64 {
        match self {
            PapPageFrame::Snapshot(f) => f.seq,
            PapPageFrame::Diff(f) => f.seq,
            PapPageFrame::TextDelta(f) => f.seq,
            PapPageFrame::Settle(f) => f.seq,
            PapPageFrame::Activated(f) => f.seq,
        }
    }
}

/// One parameter value of an invoke.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapParam {
    Text(String),
    Number(f64),
    Flag(bool),
}

/// Host -> page: run an action. Sent as the `pap_invoke` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapPageInvoke {
    /// Unique for the page's lifetime; at most [`MAX_PAP_REQUEST_ID`].
    #[ts(type = "number")]
    pub request_id: u64,
    /// The node, in the page's own ids; absent for an app verb with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub node: Option<u64>,
    /// The action's index in the page's own space.
    pub action: u32,
    #[ts(type = "Record<string, string | number | boolean>")]
    pub params: BTreeMap<String, PapParam>,
    /// The change (a UUID in text form) the action belongs to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub change_id: Option<String>,
    /// Wall-clock Unix ms after which the page must not start the action:
    /// `Invoke.deadline_unix_ms` unchanged, as a decimal string.
    #[serde(with = "u64_decimal")]
    #[ts(type = "string")]
    pub deadline_unix_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapInvokeStatus {
    Done,
    Refused,
    Failed,
}

/// Page -> host: how an invoke went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub struct PapPageResult {
    /// The invoke's `requestId`.
    #[ts(type = "number")]
    pub request_id: u64,
    pub status: PapInvokeStatus,
    /// The page's own seq of the frame that shows the result; 0 when
    /// nothing changed. The host translates it to its own seq.
    #[ts(type = "number")]
    pub result_seq: u64,
    /// For undo "app": at most 256 bytes, or the host answers FAILED.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub undo_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message: Option<String>,
}

/// What the host tells a page about PAP: `{"event": "pap_invoke", "data":
/// PapPageInvoke}`, `{"event": "pap_observed", "data": {"on": bool}}` and
/// `{"event": "pap_resync"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
#[ts(export, export_to = "../../../desktop/ui/src/gen/apps/")]
pub enum PapHostEvent {
    PapInvoke(PapPageInvoke),
    /// Whether anyone observes the page's tree now. Apps learn only this,
    /// never who observes or what was read.
    PapObserved {
        on: bool,
    },
    /// The host dropped a change the page never finished: the page opens
    /// again (`pap_open`) and sends a fresh snapshot.
    PapResync,
}

/// The `pap_invoke` event's JSON text.
pub fn pap_invoke_event(inv: &PapPageInvoke) -> String {
    serde_json::json!({ "event": "pap_invoke", "data": inv }).to_string()
}

/// The `pap_observed` event's JSON text.
pub fn pap_observed_event(on: bool) -> String {
    serde_json::to_string(&PapHostEvent::PapObserved { on }).unwrap_or_default()
}

/// The `pap_resync` event's JSON text.
pub fn pap_resync_event() -> String {
    serde_json::to_string(&PapHostEvent::PapResync).unwrap_or_default()
}

/// A u64 as a decimal string (the proto3 JSON form of uint64), read back
/// strictly: digits only, at most 20 of them, no sign or space.
mod u64_decimal {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let s = String::deserialize(d)?;
        if s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(D::Error::custom("not a u64 in decimal"));
        }
        s.parse().map_err(D::Error::custom)
    }
}

// ---- limits -----------------------------------------------------------------

fn bad(why: &str) -> Result<(), PageError> {
    Err(PageError(why.into()))
}

fn id_ok(id: u64) -> bool {
    (1..=MAX_PAGE_ID).contains(&id)
}

fn text_ok(s: &str) -> bool {
    s.len() <= MAX_STRING_BYTES
}

fn opt_text_ok(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(text_ok)
}

fn check_node(n: &PapPageNode) -> Result<(), PageError> {
    if !id_ok(n.id) {
        return bad("node id");
    }
    if n.role == Some(PapRole::Desktop) {
        return bad("role");
    }
    if ![&n.key, &n.role_raw, &n.name, &n.description]
        .into_iter()
        .all(opt_text_ok)
    {
        return bad("string too long");
    }
    if n.value
        .as_ref()
        .is_some_and(|v| v.text.is_some() && v.number.is_some())
    {
        return bad("value is text or a number");
    }
    if n.children
        .as_ref()
        .is_some_and(|c| !c.iter().copied().all(id_ok))
    {
        return bad("child id");
    }
    if n.relations
        .as_ref()
        .is_some_and(|r| r.iter().any(|r| !r.targets.iter().copied().all(id_ok)))
    {
        return bad("relation target");
    }
    Ok(())
}

fn check_actions(actions: &Option<Vec<VerbDescriptorView>>) -> Result<(), PageError> {
    for a in actions.iter().flatten() {
        if a.index == 0
            || !text_ok(&a.id)
            || !text_ok(&a.label)
            || !opt_text_ok(&a.shortcut)
            || a.params
                .iter()
                .any(|p| !text_ok(&p.name) || p.choices.iter().flatten().any(|c| !text_ok(c)))
        {
            return bad("action descriptor");
        }
    }
    Ok(())
}

fn check_focus(focus: Option<u64>) -> Result<(), PageError> {
    match focus {
        Some(f) if f != 0 && !id_ok(f) => bad("focus id"),
        _ => Ok(()),
    }
}

fn check_nodes(nodes: &[PapPageNode]) -> Result<(), PageError> {
    if nodes.len() > MAX_PART_NODES {
        return bad("too many nodes in one frame");
    }
    nodes.iter().try_for_each(check_node)
}

/// PAP's limits on a frame a page sent (its size was checked before parsing).
pub fn check_frame(f: &PapPageFrame) -> Result<(), PageError> {
    if f.seq() == 0 {
        return bad("frame seq 0");
    }
    match f {
        PapPageFrame::Snapshot(s) => {
            if !id_ok(s.root) {
                return bad("root id");
            }
            check_nodes(&s.nodes)?;
            check_focus(s.focus)?;
            check_actions(&s.actions)?;
            if let Some(d) = &s.documents
                && (d.len() > MAX_PAP_DOCUMENTS || !d.iter().all(|t| text_ok(t)))
            {
                return bad("documents");
            }
            Ok(())
        }
        PapPageFrame::Diff(d) => {
            check_nodes(&d.upserts)?;
            if !d.removed.iter().copied().all(id_ok) {
                return bad("removed id");
            }
            check_focus(d.focus)?;
            check_actions(&d.actions)
        }
        PapPageFrame::TextDelta(t) if !id_ok(t.node) => bad("node id"),
        PapPageFrame::Activated(a) if !id_ok(a.node) => bad("node id"),
        _ => Ok(()),
    }
}

/// PAP's limits on an invoke result a page sent: a request id the host can
/// have sent. A token or message too long is the host's to answer (FAILED,
/// or cut short), so the helper still hears how its invoke went; the call's
/// own size cap bounds them.
pub fn check_result(r: &PapPageResult) -> Result<(), PageError> {
    if r.request_id > MAX_PAP_REQUEST_ID {
        return bad("invoke result");
    }
    Ok(())
}
