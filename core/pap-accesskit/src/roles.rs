//! AccessKit's roles as PAP's. PAP took AccessKit's role set (spec,
//! Decisions), so each role maps to the one of the same name.

use pap_tree::Role;

macro_rules! roles {
    ($($name:ident)*) => {
        /// The PAP role of an AccessKit role.
        ///
        /// The match has no catch-all: a role a newer AccessKit adds stops
        /// the build until PAP has it too (the next free number below 1000).
        pub fn role(r: accesskit::Role) -> Role {
            match r {
                $(accesskit::Role::$name => Role::$name,)*
            }
        }

        /// Every AccessKit role, in AccessKit's order.
        pub const ROLES: &[accesskit::Role] = &[$(accesskit::Role::$name),*];
    };
}

#[rustfmt::skip]
roles! {
    Unknown
    TextRun Cell Label Image Link Row ListItem ListMarker TreeItem ListBoxOption MenuItem
    MenuListOption Paragraph GenericContainer CheckBox RadioButton TextInput Button
    DefaultButton Pane RowHeader ColumnHeader RowGroup List Table LayoutTableCell LayoutTableRow
    LayoutTable Switch Menu MultilineTextInput SearchInput DateInput DateTimeInput WeekInput
    MonthInput TimeInput EmailInput NumberInput PasswordInput PhoneNumberInput UrlInput Abbr
    Alert AlertDialog Application Article Audio Banner Blockquote Canvas Caption Caret Code
    ColorWell ComboBox EditableComboBox Complementary Comment ContentDeletion ContentInsertion
    ContentInfo Definition DescriptionList Details Dialog DisclosureTriangle Document
    EmbeddedObject Emphasis Feed FigureCaption Figure Footer Form Grid GridCell Group Header
    Heading Iframe IframePresentational ImeCandidate Keyboard Legend LineBreak ListBox Log Main
    Mark Marquee Math MenuBar MenuItemCheckBox MenuItemRadio MenuListPopup Meter Navigation Note
    PluginObject ProgressIndicator RadioGroup Region RootWebArea Ruby RubyAnnotation ScrollBar
    ScrollView Search Section SectionFooter SectionHeader Slider SpinButton Splitter Status
    Strong Suggestion SvgRoot Tab TabList TabPanel Term Time Timer TitleBar Toolbar Tooltip Tree
    TreeGrid Video WebView Window PdfActionableHighlight PdfRoot GraphicsDocument GraphicsObject
    GraphicsSymbol DocAbstract DocAcknowledgements DocAfterword DocAppendix DocBackLink
    DocBiblioEntry DocBibliography DocBiblioRef DocChapter DocColophon DocConclusion DocCover
    DocCredit DocCredits DocDedication DocEndnote DocEndnotes DocEpigraph DocEpilogue DocErrata
    DocExample DocFootnote DocForeword DocGlossary DocGlossRef DocIndex DocIntroduction
    DocNoteRef DocNotice DocPageBreak DocPageFooter DocPageHeader DocPageList DocPart DocPreface
    DocPrologue DocPullquote DocQna DocSubtitle DocTip DocToc ListGrid Terminal
}
