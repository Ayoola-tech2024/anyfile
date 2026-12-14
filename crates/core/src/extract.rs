use quick_xml::events::Event;
use quick_xml::Reader;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

/// Maximum raw file size read into memory for text extraction (16 MiB).
const MAX_EXTRACT_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum extracted text length retained per file (2 MiB).
const MAX_EXTRACTED_CHARS: usize = 2 * 1024 * 1024;

/// Extracts searchable plain text from supported document and code formats.
/// Returns `None` for binary/media files that should only be indexed by filename.
pub fn extract_text(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_EXTRACT_FILE_BYTES {
        return None;
    }

    if is_plain_text_ext(&ext) {
        return read_plain_text(path);
    }

    match ext.as_str() {
        "pdf" => extract_pdf(path),
        "docx" | "xlsx" | "pptx" | "epub" | "odt" | "ods" | "odp" => extract_zipped_xml(path),
        "doc" | "xls" | "ppt" | "rtf" => extract_legacy_strings(path),
        _ => None,
    }
}

pub fn is_plain_text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "md"
            | "markdown"
            | "rst"
            | "tex"
            | "log"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "conf"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sql"
            | "rs"
            | "py"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cs"
            | "rb"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "ps1"
    )
}

fn read_plain_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    truncate_chars(&mut text, MAX_EXTRACTED_CHARS);
    Some(text)
}

fn extract_pdf(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let result = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes));
    let mut text = result.ok()?.ok()?;
    truncate_chars(&mut text, MAX_EXTRACTED_CHARS);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn extract_zipped_xml(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let mut out = String::new();

    for i in 0..archive.len() {
        if out.len() >= MAX_EXTRACTED_CHARS {
            break;
        }
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.name().to_ascii_lowercase();
        if !(name.ends_with(".xml") || name.ends_with(".xhtml") || name.ends_with(".html")) {
            continue;
        }
        if entry.size() > MAX_EXTRACT_FILE_BYTES {
            continue;
        }

        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_err() {
            continue;
        }
        extract_xml_text_into(&buf, &mut out);
    }

    truncate_chars(&mut out, MAX_EXTRACTED_CHARS);
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn extract_xml_text_into(xml_bytes: &[u8], out: &mut String) {
    let mut reader = Reader::from_reader(Cursor::new(xml_bytes));
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();

    loop {
        if out.len() >= MAX_EXTRACTED_CHARS {
            break;
        }
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(e)) => {
                if let Ok(decoded) = e.unescape() {
                    let s = decoded.trim();
                    if !s.is_empty() {
                        if !out.is_empty() {
                            out.push(' ');
                        }
                        out.push_str(s);
                    }
                }
            }
            Ok(Event::CData(e)) => {
                let s = String::from_utf8_lossy(e.as_ref());
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(trimmed);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
}

/// Fallback for legacy binary formats (.doc, .xls, .ppt, .rtf):
/// scans contiguous printable ASCII/UTF-8 and UTF-16LE sequences (>= 4 chars).
fn extract_legacy_strings(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut out = String::new();
    scrape_ascii_runs(&bytes, 4, &mut out);
    scrape_utf16le_runs(&bytes, 4, &mut out);
    truncate_chars(&mut out, MAX_EXTRACTED_CHARS);
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn scrape_ascii_runs(bytes: &[u8], min_len: usize, out: &mut String) {
    let mut run = String::new();
    for &b in bytes {
        if (0x20..=0x7E).contains(&b) || b == b'\t' {
            run.push(b as char);
        } else {
            if run.len() >= min_len {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(run.trim());
            }
            run.clear();
        }
    }
    if run.len() >= min_len {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(run.trim());
    }
}

fn scrape_utf16le_runs(bytes: &[u8], min_len: usize, out: &mut String) {
    let mut run = String::new();
    for chunk in bytes.as_chunks::<2>().0 {
        let code = u16::from_le_bytes(*chunk);
        if (0x20..=0x7E).contains(&code) {
            run.push(code as u8 as char);
        } else {
            if run.len() >= min_len {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(run.trim());
            }
            run.clear();
        }
    }
    if run.len() >= min_len {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(run.trim());
    }
}

fn truncate_chars(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    s.truncate(idx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn extracts_plain_text_and_ignores_binary_png() {
        let tmp = std::env::temp_dir().join(format!("anyfile_ext_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let md_path = tmp.join("notes.md");
        fs::write(&md_path, "# Project Alpha\nQuarterly budget review").unwrap();
        let text = extract_text(&md_path).expect("extracts markdown");
        assert!(text.contains("Quarterly budget review"));

        let png_path = tmp.join("photo.png");
        fs::write(&png_path, [0x89, 0x50, 0x4E, 0x47]).unwrap();
        assert!(extract_text(&png_path).is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extracts_docx_zipped_xml() {
        let tmp = std::env::temp_dir().join(format!("anyfile_docx_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let docx_path = tmp.join("contract.docx");
        let file = File::create(&docx_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("word/document.xml", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"<w:document><w:body><w:p><w:r><w:t>Master Services Agreement</w:t></w:r></w:p></w:body></w:document>").unwrap();
        zip.finish().unwrap();

        let text = extract_text(&docx_path).expect("extracts docx");
        assert!(text.contains("Master Services Agreement"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn scrapes_legacy_doc_strings() {
        let tmp = std::env::temp_dir().join(format!("anyfile_doc_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let doc_path = tmp.join("legacy.doc");
        let mut payload = vec![0x00, 0x01, 0x02, 0x03];
        payload.extend_from_slice(b"Invoice Total 4500");
        payload.extend_from_slice(&[0x00, 0x00]);
        fs::write(&doc_path, payload).unwrap();

        let text = extract_text(&doc_path).expect("scrapes legacy doc");
        assert!(text.contains("Invoice Total 4500"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
