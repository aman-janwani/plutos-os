//! Role words for the outline, and role names in JSON.

use crate::node::Role;

/// The outline word for a role: "button", "text field", "check box", and so
/// on. An unknown role gives "generic"; the outline shows the raw role
/// string beside it (`generic "sparkline"`), so `raw` doesn't change the
/// word.
pub fn role_name(role: Role, _raw: Option<&str>) -> &'static str {
    use Role::*;
    match role {
        Unknown => "generic",
        TextRun => "text",
        Cell | LayoutTableCell | GridCell => "cell",
        Label => "label",
        Image => "image",
        Link => "link",
        Row | LayoutTableRow => "row",
        ListItem => "list item",
        ListMarker => "list marker",
        TreeItem => "tree item",
        ListBoxOption | MenuListOption => "option",
        MenuItem => "menu item",
        Paragraph => "paragraph",
        GenericContainer => "generic",
        CheckBox => "check box",
        RadioButton => "radio button",
        TextInput => "text field",
        Button => "button",
        DefaultButton => "default button",
        Pane => "pane",
        RowHeader => "row header",
        ColumnHeader => "column header",
        RowGroup => "row group",
        List => "list",
        Table | LayoutTable => "table",
        Switch => "switch",
        Menu | MenuListPopup => "menu",
        MultilineTextInput => "text area",
        SearchInput => "search field",
        DateInput => "date field",
        DateTimeInput => "date and time field",
        WeekInput => "week field",
        MonthInput => "month field",
        TimeInput => "time field",
        EmailInput => "email field",
        NumberInput => "number field",
        PasswordInput => "password field",
        PhoneNumberInput => "phone number field",
        UrlInput => "web address field",
        Abbr => "abbreviation",
        Alert => "alert",
        AlertDialog => "alert dialog",
        Application => "application",
        Article => "article",
        Audio => "audio",
        Banner => "banner",
        Blockquote => "quote",
        Canvas => "canvas",
        Caption => "caption",
        Caret => "caret",
        Code => "code",
        ColorWell => "color picker",
        ComboBox => "combo box",
        EditableComboBox => "editable combo box",
        Complementary => "complementary",
        Comment => "comment",
        ContentDeletion => "deletion",
        ContentInsertion => "insertion",
        ContentInfo => "content info",
        Definition => "definition",
        DescriptionList => "description list",
        Details => "details",
        Dialog => "dialog",
        DisclosureTriangle => "disclosure triangle",
        Document => "document",
        EmbeddedObject => "embedded object",
        Emphasis => "emphasis",
        Feed => "feed",
        FigureCaption => "figure caption",
        Figure => "figure",
        Footer => "footer",
        Form => "form",
        Grid => "grid",
        Group => "group",
        Header => "header",
        Heading => "heading",
        Iframe | IframePresentational => "frame",
        ImeCandidate => "input candidate",
        Keyboard => "keyboard",
        Legend => "legend",
        LineBreak => "line break",
        ListBox => "list box",
        Log => "log",
        Main => "main",
        Mark => "highlight",
        Marquee => "marquee",
        Math => "math",
        MenuBar => "menu bar",
        MenuItemCheckBox => "check menu item",
        MenuItemRadio => "radio menu item",
        Meter => "meter",
        Navigation => "navigation",
        Note => "note",
        PluginObject => "plugin",
        ProgressIndicator => "progress bar",
        RadioGroup => "radio group",
        Region => "region",
        RootWebArea => "web page",
        Ruby => "ruby",
        RubyAnnotation => "ruby annotation",
        ScrollBar => "scroll bar",
        ScrollView => "scroll area",
        Search => "search",
        Section => "section",
        SectionFooter => "section footer",
        SectionHeader => "section header",
        Slider => "slider",
        SpinButton => "spin button",
        Splitter => "splitter",
        Status => "status",
        Strong => "strong",
        Suggestion => "suggestion",
        SvgRoot | GraphicsDocument | GraphicsObject => "graphic",
        Tab => "tab",
        TabList => "tab list",
        TabPanel => "tab panel",
        Term => "term",
        Time => "time",
        Timer => "timer",
        TitleBar => "title bar",
        Toolbar => "toolbar",
        Tooltip => "tooltip",
        Tree => "tree",
        TreeGrid => "tree grid",
        Video => "video",
        WebView => "web view",
        Window => "window",
        PdfActionableHighlight => "highlight",
        PdfRoot => "pdf document",
        GraphicsSymbol => "symbol",
        DocAbstract => "abstract",
        DocAcknowledgements => "acknowledgements",
        DocAfterword => "afterword",
        DocAppendix => "appendix",
        DocBackLink => "back link",
        DocBiblioEntry => "bibliography entry",
        DocBibliography => "bibliography",
        DocBiblioRef => "bibliography reference",
        DocChapter => "chapter",
        DocColophon => "colophon",
        DocConclusion => "conclusion",
        DocCover => "cover",
        DocCredit => "credit",
        DocCredits => "credits",
        DocDedication => "dedication",
        DocEndnote => "endnote",
        DocEndnotes => "endnotes",
        DocEpigraph => "epigraph",
        DocEpilogue => "epilogue",
        DocErrata => "errata",
        DocExample => "example",
        DocFootnote => "footnote",
        DocForeword => "foreword",
        DocGlossary => "glossary",
        DocGlossRef => "glossary reference",
        DocIndex => "index",
        DocIntroduction => "introduction",
        DocNoteRef => "note reference",
        DocNotice => "notice",
        DocPageBreak => "page break",
        DocPageFooter => "page footer",
        DocPageHeader => "page header",
        DocPageList => "page list",
        DocPart => "part",
        DocPreface => "preface",
        DocPrologue => "prologue",
        DocPullquote => "pull quote",
        DocQna => "questions and answers",
        DocSubtitle => "subtitle",
        DocTip => "tip",
        DocToc => "table of contents",
        ListGrid => "list grid",
        Terminal => "terminal",
        Desktop => "desktop",
    }
}

/// True for roles a student operates: for these the outline says
/// `disabled` when the `ENABLED` bit is off. (Other nodes, such as labels
/// and windows, often don't carry the bit at all.)
pub fn is_control(role: Role) -> bool {
    use Role::*;
    matches!(
        role,
        Link | ListBoxOption
            | MenuItem
            | MenuListOption
            | CheckBox
            | RadioButton
            | TextInput
            | Button
            | DefaultButton
            | Switch
            | MultilineTextInput
            | SearchInput
            | DateInput
            | DateTimeInput
            | WeekInput
            | MonthInput
            | TimeInput
            | EmailInput
            | NumberInput
            | PasswordInput
            | PhoneNumberInput
            | UrlInput
            | ColorWell
            | ComboBox
            | EditableComboBox
            | DisclosureTriangle
            | MenuItemCheckBox
            | MenuItemRadio
            | Slider
            | SpinButton
            | Tab
            | TreeItem
    )
}

/// A role from its JSON name ("TextInput"), the AccessKit variant name the
/// proto uses. `None` for a name this reader doesn't know.
pub(crate) fn role_from_json_name(name: &str) -> Option<Role> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let mut proto = String::from("ROLE");
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            proto.push('_');
        }
        proto.push(c.to_ascii_uppercase());
    }
    Role::from_str_name(&proto)
}

/// Serde for `Vec<Role>` as JSON names; names this reader doesn't know are
/// dropped, so a newer agentd can't break an older helper.
pub(crate) mod json_names {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::node::Role;

    pub fn serialize<S: Serializer>(roles: &[Role], s: S) -> Result<S::Ok, S::Error> {
        roles.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Role>, D::Error> {
        let names = Vec::<String>::deserialize(d)?;
        Ok(names
            .iter()
            .filter_map(|n| super::role_from_json_name(n))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_name_reads_back() {
        for n in 0..2000 {
            let Ok(role) = Role::try_from(n) else {
                continue;
            };
            let json = serde_json::to_value(role).unwrap();
            assert_eq!(
                role_from_json_name(json.as_str().unwrap()),
                Some(role),
                "{json}"
            );
            assert!(!role_name(role, None).is_empty());
        }
    }
}
