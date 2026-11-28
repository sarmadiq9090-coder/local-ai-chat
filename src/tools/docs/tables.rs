//! `pdf_tables_to_excel(path, out_folder?)`: simple tables of a text PDF into
//! a new .xlsx.
//!
//! A table is found from glyph positions ([`extract::Glyph`]): glyphs on one
//! baseline form a line; a gap wider than [`COL_GAP`] × font size splits it into
//! cells; two or more consecutive lines of two or more short cells form a table
//! whose columns come from its widest line. Cell text keeps the PDF's own glyph
//! order and gets the Arabic repair of `extract`. Scanned PDFs have no glyphs,
//! so nothing is found there.
//!
//! The .xlsx (one sheet per table, right-to-left sheets for Arabic tables) is
//! written by [`xlsx`] as a small zip of SpreadsheetML parts, with `flate2`
//! (no new dependency). It is a new file (`create_new`): nothing is replaced. It
//! is recorded in the PC tools journal as a `copy` (PDF → .xlsx), so undo moves
//! the .xlsx to the Recycle Bin.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Ctx, Done, Pc, ToolError, arg, ask_user, blocking, open_file};
use crate::assistants::extract::{self, Glyph, PdfLimits};
use crate::tools::pc::{journal, safety};

/// A gap wider than this many font sizes separates two cells.
pub const COL_GAP: f64 = 1.2;
/// Tables per file at most (one sheet each).
pub const MAX_TABLES: usize = 50;
/// Median cell length at most (longer is running text in columns, not a table).
const MAX_MEDIAN_CELL: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub page: u32,
    pub rows: Vec<Vec<String>>,
    /// Mostly Arabic: columns run right to left.
    pub rtl: bool,
}

struct Cell {
    x0: f64,
    x1: f64,
    text: String,
}

fn is_arabic(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'))
}

/// The text of glyphs `idx` (in stream order), spaces where they are apart.
fn cell_text(glyphs: &[Glyph], idx: &[usize]) -> String {
    let mut s = String::new();
    let mut prev: Option<&Glyph> = None;
    for &i in idx {
        let g = &glyphs[i];
        if let Some(p) = prev {
            let gap = if g.x >= p.x {
                g.x - (p.x + p.w)
            } else {
                p.x - (g.x + g.w)
            };
            if gap > 0.15 * p.size.max(g.size) && !s.ends_with(' ') {
                s.push(' ');
            }
        }
        s.push_str(&g.text);
        prev = Some(g);
    }
    let (fixed, _) = extract::fix_arabic_pdf(s.trim());
    extract::normalize(&fixed)
}

/// Lines of cells, top to bottom.
fn lines(glyphs: &[Glyph]) -> Vec<(f64, Vec<Cell>)> {
    let mut order: Vec<usize> = (0..glyphs.len())
        .filter(|&i| !glyphs[i].text.trim().is_empty() && glyphs[i].size > 0.0)
        .collect();
    order.sort_by(|&a, &b| glyphs[a].y.total_cmp(&glyphs[b].y));
    let mut groups: Vec<(f64, f64, Vec<usize>)> = Vec::new(); // (y, size, glyphs)
    for i in order {
        let g = &glyphs[i];
        match groups.last_mut() {
            Some((y, size, v)) if (g.y - *y).abs() <= 0.5 * size.max(g.size) => v.push(i),
            _ => groups.push((g.y, g.size, vec![i])),
        }
    }
    groups
        .into_iter()
        .map(|(y, _, mut v)| {
            v.sort_by(|&a, &b| glyphs[a].x.total_cmp(&glyphs[b].x));
            let mut cells: Vec<Vec<usize>> = Vec::new();
            let mut end = f64::MIN;
            for i in v {
                let g = &glyphs[i];
                let split = g.x - end > COL_GAP * g.size;
                match cells.last_mut() {
                    Some(c) if !split => c.push(i),
                    _ => cells.push(vec![i]),
                }
                end = end.max(g.x + g.w);
            }
            let cells = cells
                .into_iter()
                .map(|mut c| {
                    let x0 = c.iter().map(|&i| glyphs[i].x).fold(f64::MAX, f64::min);
                    let x1 = c
                        .iter()
                        .map(|&i| glyphs[i].x + glyphs[i].w)
                        .fold(f64::MIN, f64::max);
                    c.sort_unstable(); // stream order inside the cell
                    Cell {
                        x0,
                        x1,
                        text: cell_text(glyphs, &c),
                    }
                })
                .filter(|c| !c.text.is_empty())
                .collect();
            (y, cells)
        })
        .collect()
}

fn median_len(rows: &[Vec<Cell>]) -> usize {
    let mut l: Vec<usize> = rows
        .iter()
        .flatten()
        .map(|c| c.text.chars().count())
        .collect();
    l.sort_unstable();
    l.get(l.len() / 2).copied().unwrap_or(0)
}

/// The tables of one page (from its glyphs).
pub fn find_tables(page: u32, glyphs: &[Glyph]) -> Vec<Table> {
    let mut out = Vec::new();
    let mut run: Vec<Vec<Cell>> = Vec::new();
    let mut flush = |run: &mut Vec<Vec<Cell>>| {
        if run.len() >= 2 && median_len(run) <= MAX_MEDIAN_CELL {
            out.push(to_table(page, std::mem::take(run)));
        }
        run.clear();
    };
    for (_, cells) in lines(glyphs) {
        if cells.len() >= 2 {
            run.push(cells);
        } else {
            flush(&mut run);
        }
    }
    flush(&mut run);
    out
}

/// Rows of cells → a grid on the columns of the widest row.
fn to_table(page: u32, rows: Vec<Vec<Cell>>) -> Table {
    let widest = rows
        .iter()
        .max_by_key(|r| r.len())
        .expect("two rows or more");
    let cols: Vec<(f64, f64)> = widest.iter().map(|c| (c.x0, c.x1)).collect();
    let rtl = rows.iter().flatten().filter(|c| is_arabic(&c.text)).count() * 2
        > rows.iter().map(Vec::len).sum::<usize>();
    let mut grid = Vec::with_capacity(rows.len());
    for r in &rows {
        let mut line = vec![String::new(); cols.len()];
        for c in r {
            let mid = (c.x0 + c.x1) / 2.0;
            let j = (0..cols.len())
                .min_by(|&a, &b| {
                    let d = |k: usize| {
                        let (x0, x1) = cols[k];
                        if mid < x0 {
                            x0 - mid
                        } else if mid > x1 {
                            mid - x1
                        } else {
                            0.0
                        }
                    };
                    d(a).total_cmp(&d(b))
                })
                .unwrap_or(0);
            if !line[j].is_empty() {
                line[j].push(' ');
            }
            line[j].push_str(&c.text);
        }
        if rtl {
            line.reverse();
        }
        grid.push(line);
    }
    Table {
        page,
        rows: grid,
        rtl,
    }
}

// ---------- .xlsx ----------

/// A minimal .xlsx writer: shared nothing, inline strings, numbers as numbers.
pub mod xlsx {
    use super::Table;

    fn esc(s: &str) -> String {
        let mut o = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '&' => o.push_str("&amp;"),
                '<' => o.push_str("&lt;"),
                '>' => o.push_str("&gt;"),
                '"' => o.push_str("&quot;"),
                // Characters XML 1.0 does not allow.
                c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
                '\u{FFFE}' | '\u{FFFF}' => {}
                c => o.push(c),
            }
        }
        o
    }

    /// `0` → `A`, `26` → `AA`.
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

    /// A plain number Excel may store as a number (no leading zeros, ≤ 15 digits).
    fn is_number(s: &str) -> bool {
        let t = s.strip_prefix('-').unwrap_or(s);
        let (int, frac) = t.split_once('.').unwrap_or((t, ""));
        !int.is_empty()
            && int.len() + frac.len() <= 15
            && int.bytes().all(|b| b.is_ascii_digit())
            && frac.bytes().all(|b| b.is_ascii_digit())
            && !(int.len() > 1 && int.starts_with('0'))
            && !(t.contains('.') && frac.is_empty())
    }

    fn sheet(t: &Table) -> String {
        let mut x = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
        );
        x.push_str(&format!(
            "<sheetViews><sheetView workbookViewId=\"0\"{}/></sheetViews><sheetData>",
            if t.rtl { " rightToLeft=\"1\"" } else { "" }
        ));
        for (r, row) in t.rows.iter().enumerate() {
            x.push_str(&format!("<row r=\"{}\">", r + 1));
            for (c, v) in row.iter().enumerate() {
                if v.is_empty() {
                    continue;
                }
                let at = format!("{}{}", col_name(c), r + 1);
                if is_number(v) {
                    x.push_str(&format!("<c r=\"{at}\"><v>{v}</v></c>"));
                } else {
                    x.push_str(&format!(
                        "<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        esc(v)
                    ));
                }
            }
            x.push_str("</row>");
        }
        x.push_str("</sheetData></worksheet>");
        x
    }

    /// The parts of the workbook: (zip name, content).
    pub fn parts(tables: &[Table]) -> Vec<(String, String)> {
        let ns = "http://schemas.openxmlformats.org";
        let n = tables.len();
        let mut types = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"{ns}/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
             <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"
        );
        let mut sheets = String::new();
        let mut rels = String::new();
        for i in 1..=n {
            types.push_str(&format!(
                "<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
            ));
            let t = &tables[i - 1];
            sheets.push_str(&format!(
                "<sheet name=\"Table {i} (p{})\" sheetId=\"{i}\" r:id=\"rId{i}\"/>",
                t.page
            ));
            rels.push_str(&format!(
                "<Relationship Id=\"rId{i}\" Type=\"{ns}/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
            ));
        }
        types.push_str("</Types>");
        rels.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"{ns}/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
            n + 1
        ));
        let mut out = vec![
            ("[Content_Types].xml".to_string(), types),
            (
                "_rels/.rels".into(),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <Relationships xmlns=\"{ns}/package/2006/relationships\">\
                     <Relationship Id=\"rId1\" Type=\"{ns}/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
                     </Relationships>"
                ),
            ),
            (
                "xl/workbook.xml".into(),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <workbook xmlns=\"{ns}/spreadsheetml/2006/main\" xmlns:r=\"{ns}/officeDocument/2006/relationships\">\
                     <sheets>{sheets}</sheets></workbook>"
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels".into(),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <Relationships xmlns=\"{ns}/package/2006/relationships\">{rels}</Relationships>"
                ),
            ),
            (
                "xl/styles.xml".into(),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <styleSheet xmlns=\"{ns}/spreadsheetml/2006/main\">\
                     <fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
                     <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
                     <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
                     <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
                     <cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>\
                     </styleSheet>"
                ),
            ),
        ];
        for (i, t) in tables.iter().enumerate() {
            out.push((format!("xl/worksheets/sheet{}.xml", i + 1), sheet(t)));
        }
        out
    }

    /// A zip (deflate) of `files`.
    pub fn zip(files: &[(String, String)]) -> std::io::Result<Vec<u8>> {
        use std::io::Write;
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        for (name, body) in files {
            let mut crc = flate2::Crc::new();
            crc.update(body.as_bytes());
            let mut enc =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(body.as_bytes())?;
            let data = enc.finish()?;
            let offset = out.len() as u32;
            // Local header: version 20, no flags, deflate, time 0, date 1980-01-01.
            le32(&mut out, 0x0403_4b50);
            for x in [20u16, 0, 8, 0, 0x21] {
                le16(&mut out, x);
            }
            le32(&mut out, crc.sum());
            le32(&mut out, data.len() as u32);
            le32(&mut out, body.len() as u32);
            le16(&mut out, name.len() as u16);
            le16(&mut out, 0);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&data);
            le32(&mut central, 0x0201_4b50);
            for x in [20u16, 20, 0, 8, 0, 0x21] {
                le16(&mut central, x);
            }
            le32(&mut central, crc.sum());
            le32(&mut central, data.len() as u32);
            le32(&mut central, body.len() as u32);
            le16(&mut central, name.len() as u16);
            for x in [0u16, 0, 0, 0] {
                le16(&mut central, x); // extra, comment, disk, internal attributes
            }
            le32(&mut central, 0); // external attributes
            le32(&mut central, offset);
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_len = central.len() as u32;
        out.extend_from_slice(&central);
        le32(&mut out, 0x0605_4b50);
        le16(&mut out, 0);
        le16(&mut out, 0);
        le16(&mut out, files.len() as u16);
        le16(&mut out, files.len() as u16);
        le32(&mut out, cd_len);
        le32(&mut out, cd_offset);
        le16(&mut out, 0);
        Ok(out)
    }
}

/// `<stem> - tables.xlsx` in `dir`, or `… (2)` … when that exists (checked
/// with [`safety::resolve`]; the write itself never replaces anything).
pub fn out_path(
    dir: &Path,
    pdf: &Path,
    rules: &safety::Rules,
) -> Result<safety::Target, ToolError> {
    let stem = pdf
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tables".into());
    for n in 1..=50 {
        let name = if n == 1 {
            format!("{stem} - tables.xlsx")
        } else {
            format!("{stem} - tables ({n}).xlsx")
        };
        let t = safety::resolve(&dir.join(name).to_string_lossy(), rules)?;
        if !t.exists() {
            return Ok(t);
        }
    }
    Err(ToolError::new(
        "exists",
        "too many table files with this name already exist; choose another out_folder",
    ))
}

/// Writes `bytes` to a new file `path` (fails if it exists).
pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

pub async fn run(ctx: &Ctx, pc: &Pc, args: &Value) -> Result<Done, ToolError> {
    let (raw, out_raw, rules) = (
        arg(args, "path").to_string(),
        arg(args, "out_folder").to_string(),
        pc.rules.clone(),
    );
    let (f, dest) = blocking(move || {
        let f = open_file(&raw, &rules, &["pdf"])?;
        let dir: PathBuf = if out_raw.is_empty() {
            f.target
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default()
        } else {
            let d = safety::resolve(&out_raw, &rules)?;
            d.existing_plain()?;
            if !d.is_dir() {
                return Err(ToolError::new(
                    "not_folder",
                    "`out_folder` must be a folder",
                ));
            }
            d.path
        };
        let dest = out_path(&dir, &f.target.path, &rules)?;
        Ok((f, dest))
    })
    .await?;
    // Writing a file: always a card (it also covers reading the PDF).
    ask_user(
        ctx,
        json!({ "name": "pdf_tables_to_excel", "path": f.shown(), "to": dest.shown() }),
        "the user did not want this Excel file",
    )
    .await?;
    let (shown, name) = (f.shown(), f.name());
    let bytes = blocking(move || f.read()).await?;
    let limits = PdfLimits {
        max_pages: super::MAX_PDF_PAGES,
        max_chars: 1_000_000,
        timeout: extract::PDF_TIMEOUT,
        glyphs: true,
    };
    let got = extract::pdf_pages(bytes, |_| true, limits)
        .await
        .map_err(|e| ToolError::new("read_error", format!("{e:#}")))?;
    super::mark_tainted(ctx);
    let mut tables: Vec<Table> = got
        .pages
        .iter()
        .flat_map(|p| find_tables(p.number, &p.glyphs))
        .collect();
    let more = tables.len() > MAX_TABLES;
    tables.truncate(MAX_TABLES);
    if tables.is_empty() {
        let why = if got.warning == Some(extract::WARN_SCANNED_PDF) {
            "this PDF has (almost) no text: it is probably scanned images, and Lemon has no OCR"
        } else {
            "no table with aligned columns was found in this PDF"
        };
        return Err(ToolError::new("no_tables", why));
    }
    let path = dest.path.clone();
    let t2 = tables.clone();
    blocking(move || {
        let zip = xlsx::zip(&xlsx::parts(&t2))
            .map_err(|e| ToolError::new("write_error", e.to_string()))?;
        write_new(&path, &zip)
            .map_err(|e| ToolError::new("write_error", format!("cannot save the Excel file: {e}")))
    })
    .await?;
    let recorded = journal::record(&pc.journal, "copy", Path::new(&shown), Some(&dest.path));
    let mut summary = format!(
        "Saved {} tables from {name} to {}:\n",
        tables.len(),
        dest.shown()
    );
    for (i, t) in tables.iter().enumerate() {
        let head = t.rows.first().map(|r| r.join(" | ")).unwrap_or_default();
        let (head, _) = super::cap(&head, 200);
        summary.push_str(&format!(
            "- sheet {}: page {}, {} rows × {} columns; first row: {head}\n",
            i + 1,
            t.page,
            t.rows.len(),
            t.rows.first().map_or(0, Vec::len)
        ));
    }
    if more || got.cut {
        summary.push_str("[only part of the PDF was read (limits)]\n");
    }
    let mut ui = json!({ "path": shown, "to": dest.shown(), "count": tables.len(),
                         "undoable": recorded.is_ok() });
    let mut content = json!({ "saved": dest.shown(), "tables": tables.len() });
    match recorded {
        Ok(e) => {
            ui["journal_id"] = json!(e.id);
            content["undo"] = json!("the user can undo this (undo_last, or the undo button)");
        }
        Err(e) => content["warning"] = json!(format!("saved, but not recorded for undo: {e}")),
    }
    content["details"] = json!(crate::tools::wrap_data(
        "وصف الجداول",
        "About the tables",
        &summary
    ));
    Ok(Done {
        content: content.to_string(),
        ui,
    })
}
