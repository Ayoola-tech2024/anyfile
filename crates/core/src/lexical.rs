use crate::crawler::{crawl_stream, FileEntry};
use crate::extract::extract_text;
use crate::protocol::SearchHit;
use crate::query::{parse_query, ParsedQuery, QueryTerm, SizeFilter};
use crate::Result;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};
use tantivy::collector::{DocSetCollector, TopDocs};
use tantivy::directory::MmapDirectory;
use tantivy::query::{
    AllQuery, BooleanQuery, Occur, Query, QueryParser, RangeQuery, RegexQuery, TermQuery,
};
use tantivy::schema::{
    Field, IndexRecordOption, Schema, Value, FAST, INDEXED, STORED, STRING, TEXT,
};
use tantivy::{doc, Index, IndexReader, ReloadPolicy, Term};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexStats {
    pub files_indexed: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexOverview {
    pub indexed_files: u64,
}

pub struct LexicalIndex {
    index: Index,
    reader: IndexReader,
    fields: SchemaFields,
    write_lock: Mutex<()>,
}

#[derive(Debug, Clone, Copy)]
struct SchemaFields {
    path_raw: Field,
    path_lower: Field,
    filename: Field,
    filename_lower: Field,
    ext: Field,
    content: Field,
    size_bytes: Field,
    modified_unix: Field,
    volume_id: Field,
    offline: Field,
}

impl LexicalIndex {
    pub fn open_or_create(index_dir: &Path) -> Result<Self> {
        let lexical_dir = index_dir.join("lexical");
        std::fs::create_dir_all(&lexical_dir)?;

        let (schema, fields) = build_schema();
        let dir = MmapDirectory::open(&lexical_dir)?;
        let index = Index::open_or_create(dir, schema)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;

        Ok(Self {
            index,
            reader,
            fields,
            write_lock: Mutex::new(()),
        })
    }

    /// Crawls `root`, extracts text for supported document/code files, and commits to Tantivy.
    pub fn index_path(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        volume_id: &str,
    ) -> Result<IndexStats> {
        self.index_path_with_options(root, ignored_dirs, volume_id, true)
    }

    pub fn index_path_with_options(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        volume_id: &str,
        extract_content: bool,
    ) -> Result<IndexStats> {
        let start = Instant::now();
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut writer = self.index.writer(50_000_000)?;
        let fields = self.fields;

        let files_indexed = crawl_stream(root, ignored_dirs, volume_id, |entry| {
            let content = if extract_content {
                extract_text(&entry.path)
            } else {
                None
            };
            upsert_entry(&mut writer, fields, &entry, content.as_deref());
            Ok(())
        })?;

        writer.commit()?;
        self.reader.reload()?;

        Ok(IndexStats {
            files_indexed,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    /// Upserts a single file (used by the background `notify` watcher).
    pub fn upsert_file(&self, path: &Path, volume_id: &str, extract_content: bool) -> Result<()> {
        let filename = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => return Ok(()),
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Ok(());
        }
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let entry = FileEntry {
            path: path.to_path_buf(),
            filename,
            ext,
            size_bytes: meta.len(),
            modified_unix,
            volume_id: volume_id.to_string(),
            offline: false,
        };
        let content = if extract_content {
            extract_text(path)
        } else {
            None
        };

        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut writer = self.index.writer(15_000_000)?;
        upsert_entry(&mut writer, self.fields, &entry, content.as_deref());
        writer.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    /// Removes a deleted file from the index by its exact path.
    pub fn remove_file(&self, path: &Path) -> Result<()> {
        let path_str = path.to_string_lossy();
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut writer: tantivy::IndexWriter<tantivy::TantivyDocument> =
            self.index.writer(15_000_000)?;
        writer.delete_term(Term::from_field_text(self.fields.path_raw, &path_str));
        writer.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    /// Marks all entries belonging to `volume_id` as online or offline without deleting them.
    pub fn set_volume_offline(&self, volume_id: &str, offline: bool) -> Result<u64> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.reader.reload()?;
        let searcher = self.reader.searcher();
        let vol_term = Term::from_field_text(self.fields.volume_id, volume_id);
        let vol_query = TermQuery::new(vol_term.clone(), IndexRecordOption::Basic);
        let doc_addrs = searcher.search(&vol_query, &DocSetCollector)?;

        if doc_addrs.is_empty() {
            return Ok(0);
        }

        let mut writer = self.index.writer(15_000_000)?;
        let mut updated = 0u64;
        let offline_val = u64::from(offline);

        for addr in doc_addrs {
            let old_doc: tantivy::TantivyDocument = searcher.doc(addr)?;
            let path_raw = old_doc
                .get_first(self.fields.path_raw)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let filename = old_doc
                .get_first(self.fields.filename)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let ext = old_doc
                .get_first(self.fields.ext)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let size_bytes = old_doc
                .get_first(self.fields.size_bytes)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let modified_unix = old_doc
                .get_first(self.fields.modified_unix)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);

            writer.delete_term(Term::from_field_text(self.fields.path_raw, &path_raw));
            let _ = writer.add_document(doc!(
                self.fields.path_raw => path_raw.as_str(),
                self.fields.path_lower => path_raw.to_ascii_lowercase(),
                self.fields.filename => filename.as_str(),
                self.fields.filename_lower => filename.to_ascii_lowercase(),
                self.fields.ext => ext.as_str(),
                self.fields.size_bytes => size_bytes,
                self.fields.modified_unix => modified_unix,
                self.fields.volume_id => volume_id,
                self.fields.offline => offline_val,
            ));
            updated += 1;
        }

        writer.commit()?;
        self.reader.reload()?;
        Ok(updated)
    }

    pub fn search(&self, raw_query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let parsed = parse_query(raw_query)?;
        if parsed.is_empty() {
            return Ok(Vec::new());
        }

        let query = self.compile_query(&parsed)?;
        let searcher = self.reader.searcher();
        let top_docs = searcher.search(&query, &TopDocs::with_limit(limit))?;

        let mut hits = Vec::with_capacity(top_docs.len());
        for (score, doc_address) in top_docs {
            let doc: tantivy::TantivyDocument = searcher.doc(doc_address)?;
            let path_str = doc
                .get_first(self.fields.path_raw)
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let filename = doc
                .get_first(self.fields.filename)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let size_bytes = doc
                .get_first(self.fields.size_bytes)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let modified_unix = doc
                .get_first(self.fields.modified_unix)
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let offline = doc
                .get_first(self.fields.offline)
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                != 0;

            hits.push(SearchHit {
                path: PathBuf::from(path_str),
                filename,
                size_bytes,
                modified_unix,
                score,
                offline,
            });
        }

        Ok(hits)
    }

    pub fn overview(&self) -> Result<IndexOverview> {
        self.reader.reload()?;
        let indexed_files = self.reader.searcher().num_docs();
        Ok(IndexOverview { indexed_files })
    }

    fn compile_query(&self, parsed: &ParsedQuery) -> Result<Box<dyn Query>> {
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();

        if parsed.include.is_empty() {
            clauses.push((Occur::Must, Box::new(AllQuery)));
        } else {
            for term in &parsed.include {
                clauses.push((Occur::Must, self.compile_term(term)?));
            }
        }

        for term in &parsed.exclude {
            clauses.push((Occur::MustNot, self.compile_term(term)?));
        }

        Ok(Box::new(BooleanQuery::new(clauses)))
    }

    fn compile_term(&self, term: &QueryTerm) -> Result<Box<dyn Query>> {
        match term {
            QueryTerm::Text(text) => {
                let pattern = format!(".*{}.*", escape_regex(text));
                let name_q = RegexQuery::from_pattern(&pattern, self.fields.filename_lower)?;
                let path_q = RegexQuery::from_pattern(&pattern, self.fields.path_lower)?;
                let content_parser = QueryParser::for_index(&self.index, vec![self.fields.content]);
                let (content_q, _) = content_parser.parse_query_lenient(text);
                Ok(Box::new(BooleanQuery::new(vec![
                    (Occur::Should, Box::new(name_q)),
                    (Occur::Should, Box::new(path_q)),
                    (Occur::Should, content_q),
                ])))
            }
            QueryTerm::Ext(ext) => {
                let t = Term::from_field_text(self.fields.ext, ext);
                Ok(Box::new(TermQuery::new(t, IndexRecordOption::Basic)))
            }
            QueryTerm::Path(subpath) => {
                let pattern = format!(".*{}.*", escape_regex(subpath));
                let q = RegexQuery::from_pattern(&pattern, self.fields.path_lower)?;
                Ok(Box::new(q))
            }
            QueryTerm::Size(filter) => Ok(self.compile_size_filter(*filter)),
        }
    }

    fn compile_size_filter(&self, filter: SizeFilter) -> Box<dyn Query> {
        match filter {
            SizeFilter::Eq(v) => {
                let t = Term::from_field_u64(self.fields.size_bytes, v);
                Box::new(TermQuery::new(t, IndexRecordOption::Basic))
            }
            SizeFilter::Gt(v) => Box::new(RangeQuery::new_u64_bounds(
                "size_bytes".to_string(),
                Bound::Excluded(v),
                Bound::Unbounded,
            )),
            SizeFilter::Gte(v) => Box::new(RangeQuery::new_u64_bounds(
                "size_bytes".to_string(),
                Bound::Included(v),
                Bound::Unbounded,
            )),
            SizeFilter::Lt(v) => Box::new(RangeQuery::new_u64_bounds(
                "size_bytes".to_string(),
                Bound::Unbounded,
                Bound::Excluded(v),
            )),
            SizeFilter::Lte(v) => Box::new(RangeQuery::new_u64_bounds(
                "size_bytes".to_string(),
                Bound::Unbounded,
                Bound::Included(v),
            )),
        }
    }
}

fn build_schema() -> (Schema, SchemaFields) {
    let mut builder = Schema::builder();
    let path_raw = builder.add_text_field("path_raw", STRING | STORED);
    let path_lower = builder.add_text_field("path_lower", STRING);
    let filename = builder.add_text_field("filename", TEXT | STORED);
    let filename_lower = builder.add_text_field("filename_lower", STRING);
    let ext = builder.add_text_field("ext", STRING | STORED);
    let content = builder.add_text_field("content", TEXT);
    let size_bytes = builder.add_u64_field("size_bytes", INDEXED | STORED | FAST);
    let modified_unix = builder.add_u64_field("modified_unix", STORED | FAST);
    let volume_id = builder.add_text_field("volume_id", STRING | STORED);
    let offline = builder.add_u64_field("offline", INDEXED | STORED | FAST);

    let schema = builder.build();
    let fields = SchemaFields {
        path_raw,
        path_lower,
        filename,
        filename_lower,
        ext,
        content,
        size_bytes,
        modified_unix,
        volume_id,
        offline,
    };
    (schema, fields)
}

fn upsert_entry(
    writer: &mut tantivy::IndexWriter,
    fields: SchemaFields,
    entry: &FileEntry,
    content: Option<&str>,
) {
    let path_str = entry.path.to_string_lossy();
    let path_term = Term::from_field_text(fields.path_raw, &path_str);
    writer.delete_term(path_term);

    let _ = writer.add_document(doc!(
        fields.path_raw => path_str.as_ref(),
        fields.path_lower => path_str.to_ascii_lowercase(),
        fields.filename => entry.filename.as_str(),
        fields.filename_lower => entry.filename.to_ascii_lowercase(),
        fields.ext => entry.ext.as_str(),
        fields.content => content.unwrap_or(""),
        fields.size_bytes => entry.size_bytes,
        fields.modified_unix => entry.modified_unix,
        fields.volume_id => entry.volume_id.as_str(),
        fields.offline => u64::from(entry.offline),
    ));
}

fn escape_regex(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn indexes_and_searches_with_filters_and_content() {
        let base = std::env::temp_dir().join(format!("anyfile_lex_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let docs_dir = base.join("files/Downloads");
        let code_dir = base.join("files/Code");
        let idx_dir = base.join("index");
        fs::create_dir_all(&docs_dir).unwrap();
        fs::create_dir_all(&code_dir).unwrap();

        fs::write(docs_dir.join("invoice_october.pdf"), vec![b'a'; 2048]).unwrap();
        fs::write(
            docs_dir.join("notes.md"),
            b"Quarterly budget review for Lagos office",
        )
        .unwrap();
        fs::write(code_dir.join("main.rs"), b"fn main() {}").unwrap();

        let index = LexicalIndex::open_or_create(&idx_dir).expect("open index");
        let stats = index
            .index_path(&base.join("files"), &["node_modules".to_string()], "usb-1")
            .expect("index files");
        assert_eq!(stats.files_indexed, 3);
        assert_eq!(index.overview().unwrap().indexed_files, 3);

        // Substring filename search
        let inv_hits = index.search("inv", 10).unwrap();
        assert_eq!(inv_hits.len(), 1);
        assert_eq!(inv_hits[0].filename, "invoice_october.pdf");

        // Content search inside notes.md
        let content_hits = index.search("lagos", 10).unwrap();
        assert_eq!(content_hits.len(), 1);
        assert_eq!(content_hits[0].filename, "notes.md");

        // Structured filter: ext + size + path
        let filtered = index
            .search("ext:pdf size:>1kb path:downloads", 10)
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].filename, "invoice_october.pdf");

        // Offline volume memory
        let updated = index.set_volume_offline("usb-1", true).unwrap();
        assert_eq!(updated, 3);
        let offline_hits = index.search("inv", 10).unwrap();
        assert_eq!(offline_hits.len(), 1);
        assert!(offline_hits[0].offline);

        // Exclusion filter
        let excluded = index.search("!ext:pdf", 10).unwrap();
        assert_eq!(excluded.len(), 2);
        assert!(excluded.iter().all(|h| h.filename != "invoice_october.pdf"));

        let _ = fs::remove_dir_all(&base);
    }
}
