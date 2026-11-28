//! Word, Excel and PowerPoint files from small fixed templates (no code from the
//! model is run: it gives text, rows or slides, and only that text is put into
//! the XML, escaped). Arabic is laid out right to left: Word paragraphs get
//! `w:bidi` and Arabic runs `w:rtl`, an Arabic sheet `rightToLeft`, Arabic slide
//! paragraphs `rtl="1"`. The font is Arial (it has Arabic letters) everywhere.

use super::zip;

pub const FONT: &str = "Arial";
const CODE_FONT: &str = "Consolas";

/// An Arabic letter (Arabic, Arabic Supplement, Presentation Forms A/B).
pub fn is_arabic_char(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}'
        | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

pub fn has_arabic(s: &str) -> bool {
    s.chars().any(is_arabic_char)
}

/// The first strong letter is Arabic (the paragraph reads right to left).
pub fn starts_rtl(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(is_arabic_char)
}

/// Text for XML: `& < > "` escaped, characters XML 1.0 forbids dropped.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_DOC: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_CORE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn rels(list: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut s = format!(r#"{XML}<Relationships xmlns="{RELS_NS}">"#);
    for (id, ty, target) in list {
        s.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#
        ));
    }
    s.push_str("</Relationships>");
    s.into_bytes()
}

fn content_types(overrides: &[(String, &str)]) -> Vec<u8> {
    let mut s = format!(
        r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (part, ty) in overrides {
        s.push_str(&format!(
            r#"<Override PartName="{part}" ContentType="{ty}"/>"#
        ));
    }
    s.push_str("</Types>");
    s.into_bytes()
}

fn core_props(title: &str) -> Vec<u8> {
    format!(
        r#"{XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>Lemon</dc:creator></cp:coreProperties>"#,
        esc(title)
    )
    .into_bytes()
}

const CT_CORE: &str = "application/vnd.openxmlformats-package.core-properties+xml";

fn package(parts: Vec<(&str, Vec<u8>)>) -> std::io::Result<Vec<u8>> {
    zip::write(
        &parts
            .into_iter()
            .map(|(n, d)| (n.to_string(), d))
            .collect::<Vec<_>>(),
    )
}

// ---------- Word ----------

/// One piece of a paragraph with its look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

/// A block of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Para(Vec<Span>),
    /// A list item: the marker as written ("•" or "3."), the text.
    Item(String, Vec<Span>),
    Quote(Vec<Span>),
    Code(Vec<String>),
    Table(Vec<Vec<Vec<Span>>>),
}

/// `**bold**`, `*italic*` / `_italic_`, `` `code` `` (no nesting beyond bold+italic).
pub fn inline(s: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Span>, bold: bool, italic: bool| {
        if !cur.is_empty() {
            out.push(Span {
                text: std::mem::take(cur),
                bold,
                italic,
                code: false,
            });
        }
    };
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`'
            && let Some(len) = chars[i + 1..].iter().position(|&x| x == '`')
        {
            flush(&mut cur, &mut out, bold, italic);
            out.push(Span {
                text: chars[i + 1..i + 1 + len].iter().collect(),
                code: true,
                ..Span::default()
            });
            i += len + 2;
            continue;
        }
        if (c == '*' || c == '_') && chars.get(i + 1) == Some(&c) {
            flush(&mut cur, &mut out, bold, italic);
            bold = !bold;
            i += 2;
            continue;
        }
        let opens = |j: usize| chars.get(j).is_some_and(|x| !x.is_whitespace());
        let star = c == '*' && (italic || opens(i + 1));
        let under =
            c == '_' && (italic || ((i == 0 || !chars[i - 1].is_alphanumeric()) && opens(i + 1)));
        if star || under {
            flush(&mut cur, &mut out, bold, italic);
            italic = !italic;
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    flush(&mut cur, &mut out, bold, italic);
    out
}

fn table_row(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_table_rule(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Markdown (the common subset a chat model writes) as blocks.
pub fn blocks(md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join(" "))));
            para.clear();
        }
    };
    let lines: Vec<&str> = md.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut out);
            let fence = &t[..3];
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                code.push(lines[i].to_string());
                i += 1;
            }
            out.push(Block::Code(code));
            i += 1;
            continue;
        }
        if t.starts_with('|') && i + 1 < lines.len() && is_table_rule(lines[i + 1]) {
            flush(&mut para, &mut out);
            let mut rows = vec![table_row(t)];
            i += 2;
            while i < lines.len() && lines[i].trim().starts_with('|') {
                rows.push(table_row(lines[i]));
                i += 1;
            }
            out.push(Block::Table(
                rows.iter()
                    .map(|r| r.iter().map(|c| inline(c)).collect())
                    .collect(),
            ));
            continue;
        }
        i += 1;
        if t.is_empty() || t == "---" || t == "***" || t == "___" {
            flush(&mut para, &mut out);
            continue;
        }
        let hashes = t.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            flush(&mut para, &mut out);
            out.push(Block::Heading(hashes as u8, inline(t[hashes..].trim())));
            continue;
        }
        if let Some(rest) = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .or_else(|| t.strip_prefix("+ "))
        {
            flush(&mut para, &mut out);
            out.push(Block::Item("•".into(), inline(rest.trim())));
            continue;
        }
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && digits < 4 && t[digits..].starts_with(". ") {
            flush(&mut para, &mut out);
            out.push(Block::Item(
                format!("{}.", &t[..digits]),
                inline(t[digits + 2..].trim()),
            ));
            continue;
        }
        if let Some(rest) = t.strip_prefix('>') {
            flush(&mut para, &mut out);
            out.push(Block::Quote(inline(rest.trim())));
            continue;
        }
        para.push(t.to_string());
    }
    flush(&mut para, &mut out);
    out
}

fn spans_text(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

fn w_run(s: &Span, extra_bold: bool) -> String {
    let rtl = !s.code && has_arabic(&s.text);
    let mut rpr = String::new();
    if s.code {
        rpr.push_str(&format!(
            r#"<w:rFonts w:ascii="{CODE_FONT}" w:hAnsi="{CODE_FONT}" w:cs="{CODE_FONT}"/>"#
        ));
    }
    if s.bold || extra_bold {
        rpr.push_str("<w:b/><w:bCs/>");
    }
    if s.italic {
        rpr.push_str("<w:i/><w:iCs/>");
    }
    if rtl {
        rpr.push_str("<w:rtl/>");
    }
    let rpr = if rpr.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{rpr}</w:rPr>")
    };
    // A line break inside a span becomes <w:br/>.
    let text = s
        .text
        .split('\n')
        .map(|part| format!(r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part)))
        .collect::<Vec<_>>()
        .join("<w:br/>");
    format!("<w:r>{rpr}{text}</w:r>")
}

/// One `w:p`: style, direction (from the text), indent, then the runs.
fn w_para(style: Option<&str>, spans: &[Span], indent: Option<u32>, force_ltr: bool) -> String {
    let rtl = !force_ltr && starts_rtl(&spans_text(spans));
    let mut ppr = String::new();
    if let Some(st) = style {
        ppr.push_str(&format!(r#"<w:pStyle w:val="{st}"/>"#));
    }
    if rtl {
        ppr.push_str("<w:bidi/>");
    }
    if let Some(ind) = indent {
        ppr.push_str(&format!(r#"<w:ind w:left="{ind}" w:hanging="360"/>"#));
    }
    let ppr = if ppr.is_empty() {
        String::new()
    } else {
        format!("<w:pPr>{ppr}</w:pPr>")
    };
    let runs: String = spans.iter().map(|s| w_run(s, false)).collect();
    format!("<w:p>{ppr}{runs}</w:p>")
}

fn w_table(rows: &[Vec<Vec<Span>>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let rtl = rows.iter().flatten().any(|c| starts_rtl(&spans_text(c)));
    let width = 9000 / cols as u32;
    let b = r#"w:val="single" w:sz="4" w:space="0" w:color="999999""#;
    let mut s = format!(
        r#"<w:tbl><w:tblPr>{}<w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top {b}/><w:left {b}/><w:bottom {b}/><w:right {b}/><w:insideH {b}/><w:insideV {b}/></w:tblBorders></w:tblPr><w:tblGrid>"#,
        if rtl { "<w:bidiVisual/>" } else { "" }
    );
    for _ in 0..cols {
        s.push_str(&format!(r#"<w:gridCol w:w="{width}"/>"#));
    }
    s.push_str("</w:tblGrid>");
    for (r, row) in rows.iter().enumerate() {
        s.push_str("<w:tr>");
        for c in 0..cols {
            let cell = row.get(c).cloned().unwrap_or_default();
            let cell: Vec<Span> = if r == 0 {
                cell.into_iter()
                    .map(|mut x| {
                        x.bold = true;
                        x
                    })
                    .collect()
            } else {
                cell
            };
            s.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
                w_para(None, &cell, None, false)
            ));
        }
        s.push_str("</w:tr>");
    }
    s.push_str("</w:tbl>");
    s
}

/// `word/document.xml` for `title` and the Markdown body.
pub fn docx_document(title: &str, md: &str) -> String {
    let mut body = String::new();
    let title_span = [Span {
        text: title.to_string(),
        ..Span::default()
    }];
    if !title.trim().is_empty() {
        body.push_str(&w_para(Some("Title"), &title_span, None, false));
    }
    for b in blocks(md) {
        body.push_str(&match b {
            Block::Heading(n, s) => w_para(Some(&format!("Heading{}", n.min(3))), &s, None, false),
            Block::Para(s) => w_para(None, &s, None, false),
            Block::Item(marker, mut s) => {
                s.insert(
                    0,
                    Span {
                        text: format!("{marker}\t"),
                        ..Span::default()
                    },
                );
                w_para(None, &s, Some(720), false)
            }
            Block::Quote(s) => w_para(Some("Quote"), &s, None, false),
            Block::Code(lines) => lines
                .iter()
                .map(|l| {
                    w_para(
                        Some("Code"),
                        &[Span {
                            text: l.clone(),
                            code: true,
                            ..Span::default()
                        }],
                        None,
                        true,
                    )
                })
                .collect(),
            Block::Table(rows) => w_table(&rows) + "<w:p/>",
        });
    }
    format!(
        r#"{XML}<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{R_NS}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/>{}</w:sectPr></w:body></w:document>"#,
        if starts_rtl(&format!("{title} {md}")) {
            "<w:bidi/>"
        } else {
            ""
        }
    )
}

fn docx_styles() -> String {
    let style = |id: &str, name: &str, ppr: &str, rpr: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>"#
        )
    };
    let heading = |n: u8, size: u32| {
        style(
            &format!("Heading{n}"),
            &format!("heading {n}"),
            &format!(
                r#"<w:keepNext/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="{}"/>"#,
                n - 1
            ),
            &format!(
                r#"<w:b/><w:bCs/><w:color w:val="1F3864"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/>"#
            ),
        )
    };
    format!(
        r#"{XML}<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{FONT}" w:hAnsi="{FONT}" w:eastAsia="{FONT}" w:cs="{FONT}"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>{}{}{}{}{}{}</w:styles>"#,
        style(
            "Title",
            "Title",
            r#"<w:spacing w:after="240"/><w:jc w:val="center"/>"#,
            r#"<w:b/><w:bCs/><w:sz w:val="40"/><w:szCs w:val="40"/>"#
        ),
        heading(1, 32),
        heading(2, 28),
        heading(3, 26),
        style(
            "Quote",
            "Quote",
            r#"<w:ind w:left="720" w:right="720"/>"#,
            r#"<w:i/><w:iCs/><w:color w:val="555555"/>"#
        ),
        style(
            "Code",
            "Code",
            r#"<w:spacing w:after="0"/>"#,
            &format!(
                r#"<w:rFonts w:ascii="{CODE_FONT}" w:hAnsi="{CODE_FONT}" w:cs="{CODE_FONT}"/><w:sz w:val="20"/><w:szCs w:val="20"/>"#
            )
        ),
    )
}

/// A whole .docx.
pub fn docx(title: &str, md: &str) -> std::io::Result<Vec<u8>> {
    const WML: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    package(vec![
        (
            "[Content_Types].xml",
            content_types(&[
                (
                    "/word/document.xml".into(),
                    &format!("{WML}.document.main+xml"),
                ),
                ("/word/styles.xml".into(), &format!("{WML}.styles+xml")),
                ("/docProps/core.xml".into(), CT_CORE),
            ]),
        ),
        (
            "_rels/.rels",
            rels(&[
                ("rId1", REL_DOC, "word/document.xml"),
                ("rId2", REL_CORE, "docProps/core.xml"),
            ]),
        ),
        ("docProps/core.xml", core_props(title)),
        (
            "word/_rels/document.xml.rels",
            rels(&[(
                "rId1",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
                "styles.xml",
            )]),
        ),
        ("word/document.xml", docx_document(title, md).into_bytes()),
        ("word/styles.xml", docx_styles().into_bytes()),
    ])
}

// ---------- Excel ----------

/// One cell as the model gave it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
}

/// `A`, `B`, … `Z`, `AA` … for column `i` (0-based).
pub fn col_name(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// Sheet names as Excel accepts them: no `[]:*?/\`, not empty, at most 31
/// characters, not "History", unique (case folded).
pub fn sheet_names(raw: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, r) in raw.iter().enumerate() {
        let clean: String = r
            .chars()
            .filter(|c| !"[]:*?/\\".contains(*c) && !c.is_control())
            .collect();
        let clean = clean.trim().trim_matches('\'').trim().to_string();
        let mut base: String = clean.chars().take(31).collect();
        if base.is_empty() || base.eq_ignore_ascii_case("history") {
            base = format!("Sheet{}", i + 1);
        }
        let mut name = base.clone();
        let mut n = 2;
        while out.iter().any(|o| o.to_lowercase() == name.to_lowercase()) {
            let suffix = format!(" ({n})");
            name = base
                .chars()
                .take(31 - suffix.chars().count())
                .collect::<String>()
                + &suffix;
            n += 1;
        }
        out.push(name);
    }
    out
}

fn sheet_xml(sheet: &Sheet) -> String {
    let rtl = sheet.rows.iter().flatten().any(|c| match c {
        Cell::Text(t) => has_arabic(t),
        _ => false,
    });
    let cols = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![8usize; cols];
    for row in &sheet.rows {
        for (i, c) in row.iter().enumerate() {
            let len = match c {
                Cell::Text(t) => t.lines().map(|l| l.chars().count()).max().unwrap_or(0),
                Cell::Number(n) => n.to_string().len(),
                _ => 5,
            };
            widths[i] = widths[i].max((len + 2).min(60));
        }
    }
    let mut s = format!(
        r#"{XML}<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{R_NS}"><sheetViews><sheetView workbookViewId="0"{}/></sheetViews><sheetFormatPr defaultRowHeight="15"/>"#,
        if rtl { r#" rightToLeft="1""# } else { "" }
    );
    if cols > 0 {
        s.push_str("<cols>");
        for (i, w) in widths.iter().enumerate() {
            s.push_str(&format!(
                r#"<col min="{0}" max="{0}" width="{w}" customWidth="1"/>"#,
                i + 1
            ));
        }
        s.push_str("</cols>");
    }
    s.push_str("<sheetData>");
    for (r, row) in sheet.rows.iter().enumerate() {
        s.push_str(&format!(r#"<row r="{}">"#, r + 1));
        // The first row is the header: bold (style 1).
        let style = if r == 0 { r#" s="1""# } else { "" };
        for (c, cell) in row.iter().enumerate() {
            let at = format!("{}{}", col_name(c), r + 1);
            match cell {
                Cell::Empty => {}
                Cell::Text(t) => s.push_str(&format!(
                    r#"<c r="{at}" t="inlineStr"{style}><is><t xml:space="preserve">{}</t></is></c>"#,
                    esc(t)
                )),
                Cell::Number(n) => {
                    s.push_str(&format!(r#"<c r="{at}"{style}><v>{n}</v></c>"#))
                }
                Cell::Bool(b) => s.push_str(&format!(
                    r#"<c r="{at}" t="b"{style}><v>{}</v></c>"#,
                    u8::from(*b)
                )),
            }
        }
        s.push_str("</row>");
    }
    s.push_str("</sheetData></worksheet>");
    s
}

/// A whole .xlsx (sheets already checked and named by [`sheet_names`]).
pub fn xlsx(title: &str, sheets: &[Sheet]) -> std::io::Result<Vec<u8>> {
    const SML: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let mut overrides = vec![
        (
            "/xl/workbook.xml".to_string(),
            format!("{SML}.sheet.main+xml"),
        ),
        ("/xl/styles.xml".to_string(), format!("{SML}.styles+xml")),
        ("/docProps/core.xml".to_string(), CT_CORE.to_string()),
    ];
    let mut wb_sheets = String::new();
    let mut wb_rels: Vec<(String, String, String)> = Vec::new();
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    for (i, sh) in sheets.iter().enumerate() {
        let n = i + 1;
        overrides.push((
            format!("/xl/worksheets/sheet{n}.xml"),
            format!("{SML}.worksheet+xml"),
        ));
        wb_sheets.push_str(&format!(
            r#"<sheet name="{}" sheetId="{n}" r:id="rId{n}"/>"#,
            esc(&sh.name)
        ));
        wb_rels.push((
            format!("rId{n}"),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet".into(),
            format!("worksheets/sheet{n}.xml"),
        ));
        parts.push((
            format!("xl/worksheets/sheet{n}.xml"),
            sheet_xml(sh).into_bytes(),
        ));
    }
    let k = sheets.len() + 1;
    wb_rels.push((
        format!("rId{k}"),
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles".into(),
        "styles.xml".into(),
    ));
    let workbook = format!(
        r#"{XML}<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="{R_NS}"><bookViews><workbookView/></bookViews><sheets>{wb_sheets}</sheets></workbook>"#
    );
    let styles = format!(
        r#"{XML}<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="{FONT}"/><family val="2"/></font><font><b/><sz val="11"/><name val="{FONT}"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    );
    let ct: Vec<(String, &str)> = overrides
        .iter()
        .map(|(a, b)| (a.clone(), b.as_str()))
        .collect();
    let rel_refs: Vec<(&str, &str, &str)> = wb_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mut all: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types(&ct)),
        (
            "_rels/.rels".into(),
            rels(&[
                ("rId1", REL_DOC, "xl/workbook.xml"),
                ("rId2", REL_CORE, "docProps/core.xml"),
            ]),
        ),
        ("docProps/core.xml".into(), core_props(title)),
        ("xl/workbook.xml".into(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), rels(&rel_refs)),
        ("xl/styles.xml".into(), styles.into_bytes()),
    ];
    all.extend(parts);
    zip::write(&all)
}

// ---------- PowerPoint ----------

pub struct Slide {
    pub title: String,
    pub bullets: Vec<String>,
}

const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P_NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const SLIDE_W: u64 = 12_192_000;
const SLIDE_H: u64 = 6_858_000;

fn a_para(text: &str, size: u32, bold: bool, bullet: bool) -> String {
    let rtl = starts_rtl(text);
    let mut ppr = format!(
        r#"<a:pPr{}{}>"#,
        if rtl {
            r#" rtl="1" algn="r""#
        } else {
            r#" algn="l""#
        },
        if bullet {
            r#" marL="342900" indent="-342900""#
        } else {
            ""
        }
    );
    if bullet {
        ppr.push_str(&format!(
            r#"<a:buFont typeface="{FONT}"/><a:buChar char="•"/>"#
        ));
    } else {
        ppr.push_str("<a:buNone/>");
    }
    ppr.push_str("</a:pPr>");
    let lang = if has_arabic(text) { "ar-SA" } else { "en-US" };
    format!(
        r#"<a:p>{ppr}<a:r><a:rPr lang="{lang}" sz="{size}"{} dirty="0"><a:latin typeface="{FONT}"/><a:cs typeface="{FONT}"/></a:rPr><a:t>{}</a:t></a:r></a:p>"#,
        if bold { r#" b="1""# } else { "" },
        esc(text)
    )
}

fn text_box(id: u32, name: &str, (x, y, w, h): (u64, u64, u64, u64), paras: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square" rtlCol="0"><a:normAutofit/></a:bodyPr><a:lstStyle/>{paras}</p:txBody></p:sp>"#
    )
}

const SP_TREE_HEAD: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

fn slide_xml(s: &Slide) -> String {
    let margin = 609_600;
    let title = text_box(
        2,
        "Title",
        (margin, 365_760, SLIDE_W - 2 * margin, 1_143_000),
        &a_para(&s.title, 3600, true, false),
    );
    let body = if s.bullets.is_empty() {
        String::new()
    } else {
        let paras: String = s
            .bullets
            .iter()
            .map(|b| a_para(b, 2400, false, true))
            .collect();
        text_box(
            3,
            "Content",
            (
                margin,
                1_645_920,
                SLIDE_W - 2 * margin,
                SLIDE_H - 1_645_920 - 548_640,
            ),
            &paras,
        )
    };
    format!(
        r#"{XML}<p:sld xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}"><p:cSld><p:spTree>{SP_TREE_HEAD}{title}{body}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
    )
}

fn theme_xml() -> String {
    let colors = [
        (
            "dk1",
            r#"<a:sysClr val="windowText" lastClr="000000"/>"#.to_string(),
        ),
        (
            "lt1",
            r#"<a:sysClr val="window" lastClr="FFFFFF"/>"#.to_string(),
        ),
        ("dk2", r#"<a:srgbClr val="1F3864"/>"#.into()),
        ("lt2", r#"<a:srgbClr val="E7E6E6"/>"#.into()),
        ("accent1", r#"<a:srgbClr val="4472C4"/>"#.into()),
        ("accent2", r#"<a:srgbClr val="ED7D31"/>"#.into()),
        ("accent3", r#"<a:srgbClr val="A5A5A5"/>"#.into()),
        ("accent4", r#"<a:srgbClr val="FFC000"/>"#.into()),
        ("accent5", r#"<a:srgbClr val="5B9BD5"/>"#.into()),
        ("accent6", r#"<a:srgbClr val="70AD47"/>"#.into()),
        ("hlink", r#"<a:srgbClr val="0563C1"/>"#.into()),
        ("folHlink", r#"<a:srgbClr val="954F72"/>"#.into()),
    ];
    let clr: String = colors
        .iter()
        .map(|(n, v)| format!("<a:{n}>{v}</a:{n}>"))
        .collect();
    let font =
        format!(r#"<a:latin typeface="{FONT}"/><a:ea typeface=""/><a:cs typeface="{FONT}"/>"#);
    let solid = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let line = r#"<a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>"#;
    format!(
        r#"{XML}<a:theme xmlns:a="{A_NS}" name="Lemon"><a:themeElements><a:clrScheme name="Lemon">{clr}</a:clrScheme><a:fontScheme name="Lemon"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="Lemon"><a:fillStyleLst>{solid}{solid}{solid}</a:fillStyleLst><a:lnStyleLst>{line}{line}{line}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{solid}{solid}{solid}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#
    )
}

/// A whole .pptx (16:9, one blank layout, title and bullets as text boxes).
pub fn pptx(title: &str, slides: &[Slide]) -> std::io::Result<Vec<u8>> {
    const PML: &str = "application/vnd.openxmlformats-officedocument.presentationml";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rtl = slides
        .iter()
        .any(|s| starts_rtl(&s.title) || s.bullets.iter().any(|b| starts_rtl(b)));
    let mut ct: Vec<(String, String)> = vec![
        (
            "/ppt/presentation.xml".into(),
            format!("{PML}.presentation.main+xml"),
        ),
        (
            "/ppt/slideMasters/slideMaster1.xml".into(),
            format!("{PML}.slideMaster+xml"),
        ),
        (
            "/ppt/slideLayouts/slideLayout1.xml".into(),
            format!("{PML}.slideLayout+xml"),
        ),
        (
            "/ppt/theme/theme1.xml".into(),
            "application/vnd.openxmlformats-officedocument.theme+xml".into(),
        ),
        ("/ppt/presProps.xml".into(), format!("{PML}.presProps+xml")),
        ("/ppt/viewProps.xml".into(), format!("{PML}.viewProps+xml")),
        (
            "/ppt/tableStyles.xml".into(),
            format!("{PML}.tableStyles+xml"),
        ),
        ("/docProps/core.xml".into(), CT_CORE.into()),
    ];
    let mut pres_rels: Vec<(String, String, String)> = vec![(
        "rId1".into(),
        format!("{REL}/slideMaster"),
        "slideMasters/slideMaster1.xml".into(),
    )];
    let mut sld_ids = String::new();
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    let layout_rel = rels(&[(
        "rId1",
        &format!("{REL}/slideLayout"),
        "../slideLayouts/slideLayout1.xml",
    )]);
    for (i, s) in slides.iter().enumerate() {
        let n = i + 1;
        ct.push((
            format!("/ppt/slides/slide{n}.xml"),
            format!("{PML}.slide+xml"),
        ));
        let rid = format!("rId{}", n + 1);
        sld_ids.push_str(&format!(r#"<p:sldId id="{}" r:id="{rid}"/>"#, 255 + n));
        pres_rels.push((rid, format!("{REL}/slide"), format!("slides/slide{n}.xml")));
        parts.push((
            format!("ppt/slides/slide{n}.xml"),
            slide_xml(s).into_bytes(),
        ));
        parts.push((
            format!("ppt/slides/_rels/slide{n}.xml.rels"),
            layout_rel.clone(),
        ));
    }
    let k = slides.len() + 2;
    for (j, (ty, target)) in [
        ("theme", "theme/theme1.xml"),
        ("presProps", "presProps.xml"),
        ("viewProps", "viewProps.xml"),
        ("tableStyles", "tableStyles.xml"),
    ]
    .iter()
    .enumerate()
    {
        pres_rels.push((
            format!("rId{}", k + j),
            format!("{REL}/{ty}"),
            target.to_string(),
        ));
    }
    let presentation = format!(
        r#"{XML}<p:presentation xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}" saveSubsetFonts="1"{}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{sld_ids}</p:sldIdLst><p:sldSz cx="{SLIDE_W}" cy="{SLIDE_H}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
        if rtl { r#" rtl="1""# } else { "" }
    );
    let master = format!(
        r#"{XML}<p:sldMaster xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{SP_TREE_HEAD}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    );
    let layout = format!(
        r#"{XML}<p:sldLayout xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}" type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>{SP_TREE_HEAD}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
    );
    let ct_refs: Vec<(String, &str)> = ct.iter().map(|(a, b)| (a.clone(), b.as_str())).collect();
    let pres_refs: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mut all: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types(&ct_refs)),
        (
            "_rels/.rels".into(),
            rels(&[
                ("rId1", REL_DOC, "ppt/presentation.xml"),
                ("rId2", REL_CORE, "docProps/core.xml"),
            ]),
        ),
        ("docProps/core.xml".into(), core_props(title)),
        ("ppt/presentation.xml".into(), presentation.into_bytes()),
        ("ppt/_rels/presentation.xml.rels".into(), rels(&pres_refs)),
        ("ppt/slideMasters/slideMaster1.xml".into(), master.into_bytes()),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels(&[
                ("rId1", &format!("{REL}/slideLayout"), "../slideLayouts/slideLayout1.xml"),
                ("rId2", &format!("{REL}/theme"), "../theme/theme1.xml"),
            ]),
        ),
        ("ppt/slideLayouts/slideLayout1.xml".into(), layout.into_bytes()),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels(&[("rId1", &format!("{REL}/slideMaster"), "../slideMasters/slideMaster1.xml")]),
        ),
        ("ppt/theme/theme1.xml".into(), theme_xml().into_bytes()),
        (
            "ppt/presProps.xml".into(),
            format!(r#"{XML}<p:presentationPr xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}"/>"#).into_bytes(),
        ),
        (
            "ppt/viewProps.xml".into(),
            format!(r#"{XML}<p:viewPr xmlns:a="{A_NS}" xmlns:r="{R_NS}" xmlns:p="{P_NS}"><p:normalViewPr><p:restoredLeft sz="15620"/><p:restoredTop sz="94660"/></p:normalViewPr><p:gridSpacing cx="76200" cy="76200"/></p:viewPr>"#).into_bytes(),
        ),
        (
            "ppt/tableStyles.xml".into(),
            format!(r#"{XML}<a:tblStyleLst xmlns:a="{A_NS}" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#).into_bytes(),
        ),
    ];
    all.extend(parts);
    zip::write(&all)
}
