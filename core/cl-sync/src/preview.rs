//! What kind of attachment a file is, and the document previews desktop shows inline
//! (`components/FileViewer.tsx`, `utils/docPreview.ts`). Shared by both apps so the rules —
//! and the limits: 6 rows × 7 columns, 8 paragraphs / 8 lines, 600 characters — are identical.
use std::io::{Cursor, Read};

use quick_xml::events::Event;
use quick_xml::Reader;

pub const MAX_TABLE_ROWS: usize = 6;
pub const MAX_TABLE_COLS: usize = 7;
pub const PREVIEW_LINES: usize = 8;
pub const PREVIEW_CHARS: usize = 600;
/// Office previews: automatic up to 5 MiB, "Preview anyway" up to 25 MiB, refused above.
pub const OFFICE_AUTO_BYTES: i64 = 5 * 1024 * 1024;
pub const OFFICE_MAX_BYTES: i64 = 25 * 1024 * 1024;
/// CSV / text read only the head.
pub const HEAD_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Gif,
    Video,
    Audio,
    Pdf,
    Excel,
    Word,
    Csv { tsv: bool },
    Text { lang: String },
    Generic,
}

fn ext(name: &str) -> String {
    let n = name.trim_end_matches(['.', ' ']);
    match n.rsplit_once('.') {
        Some((_, e)) if !e.is_empty() => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

const TEXT_MIMES: &[&str] = &[
    "application/json", "application/javascript", "application/x-javascript", "application/typescript", "application/x-typescript",
    "application/yaml", "application/x-yaml", "application/toml", "application/xml", "application/xhtml+xml", "application/ld+json",
    "application/graphql",
];
const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "yaml", "yml", "toml", "json", "jsonc", "js", "ts", "jsx", "tsx", "mjs", "cjs", "py", "rb", "go", "rs",
    "java", "kt", "swift", "c", "cpp", "h", "cs", "sh", "bash", "zsh", "fish", "env", "html", "htm", "css", "scss", "less", "xml",
    "svg", "graphql", "gql", "ini", "cfg", "conf", "properties", "sql", "log", "gitignore", "editorconfig", "prettierrc", "eslintrc",
    "babelrc",
];
const TEXT_DOTFILES: &[&str] = &["dockerfile", "makefile", "procfile", "vagrantfile", "gemfile"];

/// Desktop `langLabel`.
pub fn lang_label(mime: &str, name: &str) -> String {
    let e = ext(name);
    let m = match e.as_str() {
        "json" | "jsonc" => "JSON", "yaml" | "yml" => "YAML", "toml" => "TOML", "js" | "mjs" | "cjs" => "JS", "ts" => "TS",
        "jsx" => "JSX", "tsx" => "TSX", "py" => "Python", "rb" => "Ruby", "go" => "Go", "rs" => "Rust", "java" => "Java",
        "kt" => "Kotlin", "swift" => "Swift", "c" => "C", "cpp" => "C++", "h" => "C/C++", "cs" => "C#",
        "sh" | "bash" | "zsh" | "fish" => "Shell", "env" => "ENV", "html" | "htm" => "HTML", "css" => "CSS", "scss" => "SCSS",
        "less" => "Less", "xml" => "XML", "svg" => "SVG", "graphql" | "gql" => "GraphQL", "sql" => "SQL", "md" | "markdown" => "Markdown",
        "ini" => "INI", "cfg" | "conf" => "Config", "log" => "Log", "txt" => "Text", _ => "",
    };
    if !m.is_empty() {
        return m.into();
    }
    if ["dockerfile", "makefile", "procfile"].contains(&name.to_ascii_lowercase().as_str()) {
        return "Config".into();
    }
    if TEXT_MIMES.contains(&mime) {
        for (needle, label) in [("json", "JSON"), ("yaml", "YAML"), ("javascript", "JS"), ("typescript", "TS"), ("xml", "XML")] {
            if mime.contains(needle) {
                return label.into();
            }
        }
    }
    "Text".into()
}

/// Desktop's dispatch order: media first, then PDF, Excel, Word, CSV, text, generic.
pub fn classify(mime: &str, name: &str) -> FileKind {
    let e = ext(name);
    let mime = mime.to_ascii_lowercase();
    if mime == "image/gif" || e == "gif" {
        return FileKind::Gif;
    }
    if mime.starts_with("image/") {
        return FileKind::Image;
    }
    if mime.starts_with("video/") {
        return FileKind::Video;
    }
    if mime.starts_with("audio/") {
        return FileKind::Audio;
    }
    if mime == "application/pdf" || e == "pdf" {
        return FileKind::Pdf;
    }
    if ["xlsx", "xls", "xlsm", "xlsb", "ods"].contains(&e.as_str())
        || mime == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        || mime == "application/vnd.ms-excel"
    {
        return FileKind::Excel;
    }
    if ["docx", "doc"].contains(&e.as_str())
        || mime == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        || mime == "application/msword"
    {
        return FileKind::Word;
    }
    if mime == "text/csv" || mime == "text/tab-separated-values" || e == "csv" || e == "tsv" {
        return FileKind::Csv { tsv: mime == "text/tab-separated-values" || e == "tsv" };
    }
    if mime.starts_with("text/") || TEXT_MIMES.contains(&mime.as_str()) || (!e.is_empty() && TEXT_EXTS.contains(&e.as_str())) || TEXT_DOTFILES.contains(&name.to_ascii_lowercase().as_str()) {
        return FileKind::Text { lang: lang_label(&mime, name) };
    }
    FileKind::Generic
}

/// The mobile app's `fileSafety.ts` `EXECUTABLE_EXTENSIONS` (security review F1; desktop saves via
/// the browser's own download guard): saving one asks first.
pub fn is_executable(name: &str) -> bool {
    const EXEC: &[&str] = &[
        "exe", "scr", "bat", "cmd", "com", "pif", "msi", "msp", "msix", "appx", "lnk", "url", "vbs", "vbe", "js", "jse", "wsf", "wsh",
        "hta", "ps1", "psm1", "reg", "cpl", "msc", "jar", "app", "dmg", "pkg", "command", "workflow", "sh", "run", "bin", "appimage",
        "deb", "rpm", "desktop", "apk",
        // security-3 L-21: formats a browser or the OS runs or installs that the list above missed.
        "html", "htm", "xhtml", "svg", "ipa", "mobileconfig", "xapk", "apks", "aab", "jnlp", "scpt",
    ];
    EXEC.contains(&ext(&crate::media::sanitize_filename(name)).as_str())
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    /// At most 6 rows × 7 cells (the header row first).
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub total_cols: usize,
    /// Only the head of the file was read: counts are lower bounds ("+").
    pub partial: bool,
    pub sheet_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    Table(Table),
    /// Word paragraphs / text lines, already cut to the limits; `cut` = there was more.
    Text { text: String, cut: bool, empty: bool },
    /// 5–25 MiB Office file: "Large file — not previewed automatically." + "Preview anyway".
    NeedsConsent,
    Unavailable(String),
}

fn cut_text(parts: impl Iterator<Item = String>) -> (String, bool) {
    let mut out = String::new();
    let mut cut = false;
    for (i, p) in parts.enumerate() {
        if i >= PREVIEW_LINES {
            cut = true;
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&p);
        if out.chars().count() > PREVIEW_CHARS {
            out = out.chars().take(PREVIEW_CHARS).collect();
            cut = true;
            break;
        }
    }
    (out, cut)
}

/// A preview of `bytes` for its kind. `sheet` picks the workbook sheet; `force` = the user
/// tapped "Preview anyway".
pub fn preview(kind: &FileKind, bytes: &[u8], sheet: usize, force: bool) -> Preview {
    let size = bytes.len() as i64;
    match kind {
        FileKind::Excel | FileKind::Word => {
            if size > OFFICE_MAX_BYTES {
                return Preview::Unavailable(format!("Too large to preview ({:.1} MB).", size as f64 / 1_048_576.0));
            }
            if size > OFFICE_AUTO_BYTES && !force {
                return Preview::NeedsConsent;
            }
            let r = if matches!(kind, FileKind::Excel) { xlsx(bytes, sheet).map(Preview::Table) } else { docx(bytes) };
            r.unwrap_or_else(|e| Preview::Unavailable(e))
        }
        FileKind::Csv { tsv } => Preview::Table(csv(bytes, *tsv)),
        FileKind::Text { .. } => {
            let head = &bytes[..bytes.len().min(HEAD_BYTES)];
            let text = String::from_utf8_lossy(head);
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let (t, cut) = cut_text(lines.into_iter());
            Preview::Text { empty: t.trim().is_empty(), text: t, cut: cut || bytes.len() > HEAD_BYTES }
        }
        _ => Preview::Unavailable("Preview unavailable.".into()),
    }
}

fn csv(bytes: &[u8], tsv: bool) -> Table {
    let partial = bytes.len() > HEAD_BYTES;
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(HEAD_BYTES)]).into_owned();
    let sep = if tsv { '\t' } else { ',' };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut total_cols = 0;
    let mut lines: Vec<&str> = text.lines().collect();
    if partial {
        lines.pop(); // the last line was cut mid-way
    }
    for line in &lines {
        if line.is_empty() {
            continue;
        }
        let cells = split_csv_line(line, sep);
        total_cols = total_cols.max(cells.len());
        if rows.len() < MAX_TABLE_ROWS {
            rows.push(cells.into_iter().take(MAX_TABLE_COLS).collect());
        }
    }
    let total_rows = lines.iter().filter(|l| !l.is_empty()).count();
    Table { rows, total_rows, total_cols, partial, sheet_names: vec![] }
}

fn split_csv_line(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Decompressed-size caps per part (zip bombs): previews only ever need the start of a part. A part over its cap is read lossily up to
/// the cap (so a cut mid-character cannot make it vanish) and the preview is marked truncated.
pub(crate) const ZIP_SMALL_PART_MAX: u64 = 1024 * 1024; // workbook.xml, rels
pub(crate) const ZIP_SHARED_PART_MAX: u64 = 8 * 1024 * 1024; // sharedStrings.xml
pub(crate) const ZIP_BODY_PART_MAX: u64 = 16 * 1024 * 1024; // sheet / document.xml
/// Cells read from one sheet, text collected from one docx, and sheet names kept: past these the preview degrades to a truncated one.
pub(crate) const XLSX_MAX_CELLS: usize = 250_000;
pub(crate) const DOCX_MAX_TEXT_BYTES: usize = 1024 * 1024;
const XLSX_MAX_SHEET_NAMES: usize = 256;
const SHEET_NAME_CHARS: usize = 64;

fn zip_entry(z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    zip_entry_capped(z, name, ZIP_BODY_PART_MAX).map(|(s, _)| s)
}

/// The part's text (lossy UTF-8) and whether it was cut at `max` decompressed bytes.
fn zip_entry_capped(z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str, max: u64) -> Option<(String, bool)> {
    let f = z.by_name(name).ok()?;
    let mut buf = Vec::new();
    f.take(max + 1).read_to_end(&mut buf).ok()?;
    let cut = buf.len() as u64 > max;
    buf.truncate(max as usize);
    Some((String::from_utf8_lossy(&buf).into_owned(), cut))
}

/// `s` cut to at most `max` characters.
fn clip_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Literal text of a text event, or the character an entity reference stands for
/// (quick-xml reports `&amp;` / `&#38;` as their own events).
fn text_of(ev: &Event) -> Option<String> {
    match ev {
        Event::Text(t) => Some(t.as_ref().to_owned()),
        Event::GeneralRef(r) => {
            if let Ok(Some(c)) = r.resolve_char_ref() {
                return Some(c.to_string());
            }
            let name = r.borrow().into_inner();
            quick_xml::escape::unescape(&format!("&{name};")).ok().map(|c| c.into_owned())
        }
        _ => None,
    }
}

/// Text of every element named `tag` (e.g. `t`) inside each `group` element (e.g. `si`, `p`).
fn grouped_text(xml: &str, group: &str, tag: &str, limit: usize) -> Vec<String> {
    grouped_text_capped(xml, group, tag, limit, usize::MAX)
}

/// The shared-string table of a sheet is only ever indexed by cells the preview shows: more than this many entries, or more than
/// [`XLSX_SHARED_MAX_BYTES`] of text in total, is hostile (a 102 KB file held ~1M empty entries and blocked a thread for 4 s).
/// Entries past either cap are left out, so a cell that points at one renders empty.
pub(crate) const XLSX_SHARED_MAX_ENTRIES: usize = 50_000;
pub(crate) const XLSX_SHARED_MAX_BYTES: usize = 4 * 1024 * 1024;

/// [`grouped_text`] that also stops once `max_bytes` of text have been collected.
fn grouped_text_capped(xml: &str, group: &str, tag: &str, limit: usize, max_bytes: usize) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut bytes = 0usize;
    let mut cur: Option<String> = None;
    let mut in_tag = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == group => cur = Some(String::new()),
            Ok(Event::Start(e)) if e.local_name().as_ref() == tag => in_tag = true,
            Ok(Event::End(e)) if e.local_name().as_ref() == tag => in_tag = false,
            Ok(Event::Empty(e)) if e.local_name().as_ref() == group => {
                out.push(String::new());
                if out.len() >= limit {
                    break;
                }
            }
            Ok(ev @ (Event::Text(_) | Event::GeneralRef(_))) if in_tag => {
                if let (Some(c), Some(s)) = (cur.as_mut(), text_of(&ev)) {
                    bytes = bytes.saturating_add(s.len());
                    if bytes > max_bytes {
                        break;
                    }
                    c.push_str(&s);
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == group => {
                if let Some(c) = cur.take() {
                    out.push(c);
                    if out.len() >= limit {
                        break;
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn docx(bytes: &[u8]) -> Result<Preview, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "Preview unavailable.".to_owned())?;
    let (xml, _) = zip_entry_capped(&mut z, "word/document.xml", ZIP_BODY_PART_MAX).ok_or("Preview unavailable.")?;
    let paras: Vec<String> = grouped_text_capped(&xml, "p", "t", 4096, DOCX_MAX_TEXT_BYTES).into_iter().filter(|p| !p.trim().is_empty()).collect();
    let (text, cut) = cut_text(paras.into_iter());
    Ok(Preview::Text { empty: text.trim().is_empty(), text, cut })
}

/// The widest sheet XLSX allows is column XFD (16 384). A cell reference past it is hostile (`ZZZZZZ1` made `row.resize` ask for
/// ~7.7 GB and abort the whole process while the preview auto-rendered; security-1 F-04): such a cell is skipped by the caller.
pub(crate) const XLSX_MAX_COLS: usize = 16_384;

fn col_index(cell_ref: &str) -> usize {
    let mut n = 0usize;
    for c in cell_ref.chars().take_while(|c| c.is_ascii_alphabetic()) {
        n = n.saturating_mul(26).saturating_add(c.to_ascii_uppercase() as usize - 'A' as usize + 1);
        if n > XLSX_MAX_COLS { return usize::MAX; }
    }
    n.saturating_sub(1)
}

fn xlsx(bytes: &[u8], sheet: usize) -> Result<Table, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "Preview unavailable.".to_owned())?;
    let (workbook, mut partial) = zip_entry_capped(&mut z, "xl/workbook.xml", ZIP_SMALL_PART_MAX).ok_or("Preview unavailable.")?;
    let rels = zip_entry_capped(&mut z, "xl/_rels/workbook.xml.rels", ZIP_SMALL_PART_MAX).map(|(x, _)| x).unwrap_or_default();
    // A cell shows at most PREVIEW_CHARS characters, so no table entry is kept longer: a cell that points at a huge entry cannot
    // clone it (I-01: 500k cells x a 1 MB entry asked the allocator for 8 GB).
    let shared: Vec<String> = zip_entry_capped(&mut z, "xl/sharedStrings.xml", ZIP_SHARED_PART_MAX)
        .map(|(x, cut)| {
            partial |= cut;
            grouped_text_capped(&x, "si", "t", XLSX_SHARED_MAX_ENTRIES, XLSX_SHARED_MAX_BYTES)
                .into_iter()
                .map(|e| clip_chars(&e, PREVIEW_CHARS).to_owned())
                .collect()
        })
        .unwrap_or_default();
    // Sheets in workbook order: (name, relationship id) → target part.
    let mut sheets: Vec<(String, String)> = Vec::new();
    let mut r = Reader::from_str(&workbook);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                let mut name = String::new();
                let mut rid = String::new();
                for a in e.attributes().flatten() {
                    let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|c| c.into_owned()).unwrap_or_default();
                    match a.key.local_name().as_ref() {
                        "name" => name = v,
                        "id" => rid = v,
                        _ => {}
                    }
                }
                if sheets.len() < XLSX_MAX_SHEET_NAMES {
                    sheets.push((clip_chars(&name, SHEET_NAME_CHARS).to_owned(), rid));
                } else {
                    partial = true;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("Preview unavailable.".into());
    }
    let (_, rid) = &sheets[sheet.min(sheets.len() - 1)];
    let mut target = format!("worksheets/sheet{}.xml", sheet.min(sheets.len() - 1) + 1);
    let mut rr = Reader::from_str(&rels);
    loop {
        match rr.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                let mut id = String::new();
                let mut t = String::new();
                for a in e.attributes().flatten() {
                    let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|c| c.into_owned()).unwrap_or_default();
                    match a.key.local_name().as_ref() {
                        "Id" => id = v,
                        "Target" => t = v,
                        _ => {}
                    }
                }
                if &id == rid {
                    target = t;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let part = format!("xl/{}", target.trim_start_matches("/xl/").trim_start_matches('/'));
    let (xml, sheet_cut) = zip_entry_capped(&mut z, &part, ZIP_BODY_PART_MAX).ok_or("Preview unavailable.")?;
    partial |= sheet_cut;

    let mut cells = 0usize;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total_rows, mut total_cols) = (0usize, 0usize);
    let mut r = Reader::from_str(&xml);
    let mut row: Vec<String> = Vec::new();
    let (mut col, mut ctype, mut in_value) = (0usize, String::new(), false);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "row" => row = Vec::new(),
            Ok(Event::Start(e)) if e.local_name().as_ref() == "c" => {
                ctype.clear();
                for a in e.attributes().flatten() {
                    let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|c| c.into_owned()).unwrap_or_default();
                    match a.key.local_name().as_ref() {
                        "r" => col = col_index(&v),
                        "t" => ctype = v,
                        _ => {}
                    }
                }
            }
            Ok(Event::Start(e)) if matches!(e.local_name().as_ref(), "v" | "t") => in_value = true,
            Ok(Event::End(e)) if matches!(e.local_name().as_ref(), "v" | "t") => in_value = false,
            Ok(ev @ (Event::Text(_) | Event::GeneralRef(_))) if in_value => {
                let raw = text_of(&ev).unwrap_or_default();
                let val = match ctype.as_str() {
                    "s" => raw.trim().parse::<usize>().ok().and_then(|i| shared.get(i).map(|e| e.as_str())).unwrap_or_default().to_owned(),
                    _ if raw.len() > PREVIEW_CHARS * 4 => clip_chars(&raw, PREVIEW_CHARS).to_owned(),
                    "b" => if raw == "1" { "TRUE".into() } else { "FALSE".into() },
                    _ => raw,
                };
                cells += 1;
                if cells > XLSX_MAX_CELLS {
                    partial = true; // a sheet of this many cells is not a spreadsheet anyone sent to be previewed
                    break;
                }
                if col >= XLSX_MAX_COLS { continue; } // out of range (F-04): never size a row from a sender-chosen reference
                total_cols = total_cols.max(col + 1);
                // Only the cells the preview draws are kept: first rows, first columns, each at most PREVIEW_CHARS characters.
                if col >= MAX_TABLE_COLS || rows.len() >= MAX_TABLE_ROWS {
                    continue;
                }
                if row.len() <= col {
                    row.resize(col + 1, String::new());
                }
                let have = row[col].chars().count();
                if have < PREVIEW_CHARS {
                    row[col].push_str(clip_chars(&val, PREVIEW_CHARS - have));
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "row" => {
                total_rows += 1;
                if rows.len() < MAX_TABLE_ROWS {
                    rows.push(row.iter().take(MAX_TABLE_COLS).cloned().collect());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(Table { rows, total_rows, total_cols, partial, sheet_names: sheets.into_iter().map(|s| s.0).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            for (n, c) in files {
                w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(c.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn classifies_like_desktop() {
        assert_eq!(classify("image/png", "a.png"), FileKind::Image);
        assert_eq!(classify("application/octet-stream", "a.GIF"), FileKind::Gif);
        assert_eq!(classify("", "report.pdf"), FileKind::Pdf);
        assert_eq!(classify("", "sheet.xlsx"), FileKind::Excel);
        assert_eq!(classify("application/msword", "x"), FileKind::Word);
        assert_eq!(classify("", "data.tsv"), FileKind::Csv { tsv: true });
        assert_eq!(classify("", "main.rs"), FileKind::Text { lang: "Rust".into() });
        assert_eq!(classify("application/json", "noext"), FileKind::Text { lang: "JSON".into() });
        assert_eq!(classify("", "Dockerfile"), FileKind::Text { lang: "Config".into() });
        assert_eq!(classify("application/zip", "a.zip"), FileKind::Generic);
        assert_eq!(classify("", "b.xlsb"), FileKind::Excel);
        assert_eq!(classify("", "x.rb"), FileKind::Text { lang: "Ruby".into() });
        assert!(is_executable("pkg.deb"));
        assert!(is_executable("setup.EXE"));
        assert!(is_executable("invoice\u{202E}txt.apk"));
        assert!(!is_executable("photo.jpg"));
        // security-3 L-21: an invisible character after the extension no longer hides it, and the web / installer formats ask too.
        for n in ["evil.apk\u{2060}", "evil.ap\u{00AD}k", "evil.exe\u{E0041}", "evil\u{061C}.apk", "page.html", "x.SVG", "profile.mobileconfig", "app.aab"] {
            assert!(is_executable(n), "{n:?}");
        }
        assert!(!is_executable("notes.txt") && !is_executable("holiday \u{1F4F7}\u{FE0F}.jpg"));
    }

    #[test]
    fn csv_and_text_previews() {
        let mut csv_text = String::from("name,\"quoted, comma\",c\n");
        for i in 0..20 {
            csv_text.push_str(&format!("r{i},{i},{},x,y,z,w,v\n", i * 2));
        }
        let Preview::Table(t) = preview(&FileKind::Csv { tsv: false }, csv_text.as_bytes(), 0, false) else { panic!() };
        assert_eq!(t.rows.len(), 6);
        assert_eq!(t.rows[0], ["name", "quoted, comma", "c"]);
        assert_eq!((t.total_rows, t.total_cols, t.partial), (21, 8, false));
        assert_eq!(t.rows[1].len(), 7);
        let lines = (1..=12).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let Preview::Text { text, cut, .. } = preview(&FileKind::Text { lang: "Text".into() }, lines.as_bytes(), 0, false) else { panic!() };
        assert_eq!(text.lines().count(), 8);
        assert!(cut);
    }

    #[test]
    fn office_previews() {
        let docx_bytes = zip_of(&[("word/document.xml", r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> world &amp; co</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#)]);
        assert_eq!(preview(&FileKind::Word, &docx_bytes, 0, false), Preview::Text { text: "Hello world & co\nSecond".into(), cut: false, empty: false });
        let xlsx_bytes = zip_of(&[
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/><sheet name="Notes" sheetId="2" r:id="rId2"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", r#"<sst><si><t>Item</t></si><si><t>Cost</t></si><si><r><t>Rich</t></r><r><t> text</t></r></si></sst>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="C2"><v>42.5</v></c><c r="D2" t="b"><v>1</v></c></row></sheetData></worksheet>"#),
            ("xl/worksheets/sheet2.xml", r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>inline</t></is></c></row></sheetData></worksheet>"#),
        ]);
        let Preview::Table(t) = preview(&FileKind::Excel, &xlsx_bytes, 0, false) else { panic!() };
        assert_eq!(t.sheet_names, ["Budget", "Notes"]);
        assert_eq!(t.rows, vec![vec!["Item".to_owned(), String::new(), "Cost".into()], vec!["Rich text".into(), String::new(), "42.5".into(), "TRUE".into()]]);
        assert_eq!((t.total_rows, t.total_cols), (2, 4));
        let Preview::Table(t2) = preview(&FileKind::Excel, &xlsx_bytes, 1, false) else { panic!() };
        assert_eq!(t2.rows, vec![vec!["inline".to_owned()]]);
        // Size gates.
        let big = vec![0u8; (OFFICE_AUTO_BYTES + 1) as usize];
        assert_eq!(preview(&FileKind::Word, &big, 0, false), Preview::NeedsConsent);
        assert!(matches!(preview(&FileKind::Word, &big, 0, true), Preview::Unavailable(_)));
        assert!(matches!(preview(&FileKind::Excel, b"not a zip", 0, false), Preview::Unavailable(_)));
    }

    /// security-1 F-04: a cell reference far past XFD (`ZZZZZZ1`) used to make the preview ask for gigabytes and abort the process.
    #[test]
    fn an_xlsx_cell_reference_past_the_last_column_is_skipped_not_allocated() {
        assert_eq!(col_index("A1"), 0);
        assert_eq!(col_index("XFD1"), 16_383);
        assert_eq!(col_index("XFE1"), usize::MAX);
        assert_eq!(col_index(&"Z".repeat(40)), usize::MAX, "no overflow either");
        let bytes = zip_of(&[
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row r="1"><c r="A1"><v>ok</v></c><c r="ZZZZZZZZ1"><v>boom</v></c></row></sheetData></worksheet>"#),
        ]);
        let Preview::Table(t) = preview(&FileKind::Excel, &bytes, 0, false) else { panic!() };
        assert_eq!(t.rows, vec![vec!["ok".to_owned()]]);
        assert_eq!(t.total_cols, 1);
    }

    /// security-2 F-04 remainder: a sharedStrings part with a huge number of entries, or a huge amount of text, is cut off.
    #[test]
    fn a_hostile_shared_strings_table_is_capped_in_entries_and_bytes() {
        let many = format!("<sst>{}</sst>", "<si/>".repeat(XLSX_SHARED_MAX_ENTRIES * 4));
        assert_eq!(grouped_text_capped(&many, "si", "t", XLSX_SHARED_MAX_ENTRIES, XLSX_SHARED_MAX_BYTES).len(), XLSX_SHARED_MAX_ENTRIES);
        let fat = format!("<sst>{}</sst>", "<si><t>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</t></si>".repeat(200_000));
        let got = grouped_text_capped(&fat, "si", "t", XLSX_SHARED_MAX_ENTRIES, XLSX_SHARED_MAX_BYTES);
        assert!(got.iter().map(String::len).sum::<usize>() <= XLSX_SHARED_MAX_BYTES, "text budget respected");
        assert!(got.len() < 200_000);
        // an ordinary table is untouched
        let ok = grouped_text_capped("<sst><si><t>a</t></si><si><t>b</t></si></sst>", "si", "t", XLSX_SHARED_MAX_ENTRIES, XLSX_SHARED_MAX_BYTES);
        assert_eq!(ok, vec!["a".to_owned(), "b".to_owned()]);
    }

    fn sheet_book(shared: &str, sheet: &str) -> Vec<u8> {
        zip_of(&[
            ("xl/workbook.xml", r#"<workbook xmlns:r="r"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
        ])
    }

    /// Audit input I-01: one 1 MiB shared string referenced by thousands of cells of the same row was cloned and appended per cell
    /// (the original repro asked the allocator for 8 GB and aborted). Cells now hold at most PREVIEW_CHARS characters.
    #[test]
    fn many_cells_pointing_at_one_huge_shared_string_stay_small() {
        let shared = format!("<sst><si><t>{}</t></si></sst>", "a".repeat(1024 * 1024));
        let cells = r#"<c r="A1" t="s"><v>0</v></c>"#.repeat(6000);
        let sheet = format!("<worksheet><sheetData><row r=\"1\">{cells}</row></sheetData></worksheet>");
        let Preview::Table(t) = preview(&FileKind::Excel, &sheet_book(&shared, &sheet), 0, false) else { panic!() };
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0][0].chars().count(), PREVIEW_CHARS);
    }

    #[test]
    fn a_sheet_with_too_many_cells_degrades_to_a_truncated_preview() {
        let cells = r#"<c r="A1"><v>1</v></c>"#.repeat(XLSX_MAX_CELLS + 10);
        let sheet = format!("<worksheet><sheetData><row r=\"1\">{cells}</row></sheetData></worksheet>");
        let Preview::Table(t) = preview(&FileKind::Excel, &sheet_book("<sst/>", &sheet), 0, false) else { panic!() };
        assert!(t.partial, "marked truncated");
        assert!(t.rows.iter().all(|r| r.iter().all(|c| c.chars().count() <= PREVIEW_CHARS)));
    }

    #[test]
    fn a_part_over_the_decompressed_cap_is_read_to_the_cap_not_dropped() {
        let big = format!("<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>ok</v></c></row>{}</sheetData></worksheet>", " ".repeat(17 * 1024 * 1024));
        let Preview::Table(t) = preview(&FileKind::Excel, &sheet_book("<sst/>", &big), 0, false) else { panic!() };
        assert!(t.partial);
        assert_eq!(t.rows, vec![vec!["ok".to_owned()]]);
    }

    #[test]
    fn a_docx_with_endless_text_is_budgeted() {
        let doc = format!("<w:document><w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body></w:document>", "x".repeat(8 * 1024 * 1024));
        let bytes = zip_of(&[("word/document.xml", &doc)]);
        match preview(&FileKind::Word, &bytes, 0, false) {
            Preview::Text { text, .. } => assert!(text.chars().count() <= PREVIEW_CHARS),
            other => panic!("{other:?}"),
        }
    }
}
