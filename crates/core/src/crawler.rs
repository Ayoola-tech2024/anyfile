use crate::Result;
use ignore::WalkBuilder;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub filename: String,
    pub ext: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub volume_id: String,
    pub offline: bool,
}

/// Streams files under `root` without buffering all entries in memory.
/// Skips any directory whose name matches `ignored_dirs`.
pub fn crawl_stream<F>(
    root: &Path,
    ignored_dirs: &[String],
    volume_id: &str,
    mut on_entry: F,
) -> Result<u64>
where
    F: FnMut(FileEntry) -> Result<()>,
{
    let ignored: Vec<String> = ignored_dirs.to_vec();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .ignore(false)
        .parents(false)
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().is_some_and(|ft| ft.is_dir()) {
                if let Some(name) = entry.file_name().to_str() {
                    return !ignored.iter().any(|skip| skip == name);
                }
            }
            true
        })
        .build();

    let mut count = 0u64;
    for result in walker {
        let entry = match result {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }

        let path = entry.into_path();
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if filename.is_empty() {
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let (size_bytes, modified_unix) = match std::fs::metadata(&path) {
            Ok(meta) => {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                (meta.len(), modified)
            }
            Err(_) => (0, 0),
        };

        on_entry(FileEntry {
            path,
            filename,
            ext,
            size_bytes,
            modified_unix,
            volume_id: volume_id.to_string(),
            offline: false,
        })?;
        count += 1;
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn crawler_skips_ignored_dirs_and_collects_metadata() {
        let tmp = std::env::temp_dir().join(format!("anyfile_crawl_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("docs")).unwrap();
        fs::create_dir_all(tmp.join("node_modules/pkg")).unwrap();
        fs::write(tmp.join("docs/Invoice.PDF"), b"hello world").unwrap();
        fs::write(tmp.join("node_modules/pkg/index.js"), b"ignored").unwrap();

        let mut entries = Vec::new();
        let count = crawl_stream(&tmp, &["node_modules".to_string()], "vol-test", |entry| {
            entries.push(entry);
            Ok(())
        })
        .expect("crawl succeeds");

        let _ = fs::remove_dir_all(&tmp);
        assert_eq!(count, 1);
        assert_eq!(entries[0].filename, "Invoice.PDF");
        assert_eq!(entries[0].ext, "pdf");
        assert_eq!(entries[0].size_bytes, 11);
        assert_eq!(entries[0].volume_id, "vol-test");
        assert!(!entries[0].offline);
    }
}
