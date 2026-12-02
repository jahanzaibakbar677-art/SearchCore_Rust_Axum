use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;
use tantivy::collector::TopDocs;
use tantivy::directory::MmapDirectory;
use tantivy::query::{AllQuery, BooleanQuery, Occur, Query, QueryParser, RangeQuery, TermQuery};
use tantivy::schema::{
    Field, IndexRecordOption, Schema, SchemaBuilder, TextFieldIndexing, TextOptions, FAST, INDEXED,
    STORED, STRING,
};
use tantivy::snippet::SnippetGenerator;
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::error::AppError;

const WRITER_HEAP_BYTES: usize = 50_000_000; // 50MB, modest default for a portfolio-scale index

/// Thin, thread-safe wrapper around a Tantivy index: owns the schema field
/// handles, a long-lived `IndexWriter` guarded by a mutex (only one caller
/// ever mutates the index at a time — there is no concurrent-read use case
/// for the writer itself, reads go through `reader` below instead), and an
/// `IndexReader` that reloads automatically after each commit.
pub struct SearchIndex {
    pub index: Index,
    writer: Mutex<IndexWriter>,
    reader: IndexReader,
    pub f_id: Field,
    pub f_owner_id: Field,
    pub f_title: Field,
    pub f_description: Field,
    pub f_content: Field,
    pub f_category: Field,
    pub f_created_at_ts: Field,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub owner_id: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub score: f32,
    pub title_snippet: Option<String>,
    pub description_snippet: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub owner_id: Option<String>,
    pub category: Option<String>,
    pub created_after_ts: Option<i64>,
    pub created_before_ts: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

fn build_schema() -> (Schema, [Field; 7]) {
    let mut builder: SchemaBuilder = Schema::builder();

    let id_options = STRING | STORED;
    let f_id = builder.add_text_field("id", id_options.clone());
    let f_owner_id = builder.add_text_field("owner_id", STRING | STORED);

    let text_indexing =
        TextFieldIndexing::default().set_index_option(IndexRecordOption::WithFreqsAndPositions);
    let text_opts = TextOptions::default()
        .set_indexing_options(text_indexing)
        .set_stored();

    let f_title = builder.add_text_field("title", text_opts.clone());
    let f_description = builder.add_text_field("description", text_opts.clone());
    let f_content = builder.add_text_field("content", text_opts);

    let f_category = builder.add_text_field("category", STRING | STORED);
    let f_created_at_ts = builder.add_i64_field("created_at_ts", INDEXED | STORED | FAST);

    let schema = builder.build();
    (
        schema,
        [
            f_id,
            f_owner_id,
            f_title,
            f_description,
            f_content,
            f_category,
            f_created_at_ts,
        ],
    )
}

impl SearchIndex {
    pub fn open_or_create(dir: &str) -> Result<Self, AppError> {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::Internal(format!("failed to create index dir: {e}")))?;

        let (schema, fields) = build_schema();
        let mmap_dir = MmapDirectory::open(Path::new(dir))
            .map_err(|e| AppError::Internal(format!("failed to open index directory: {e}")))?;

        let index = Index::open_or_create(mmap_dir, schema)?;
        let writer = index.writer(WRITER_HEAP_BYTES)?;
        let reader: IndexReader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;

        let [f_id, f_owner_id, f_title, f_description, f_content, f_category, f_created_at_ts] =
            fields;

        Ok(Self {
            index,
            writer: Mutex::new(writer),
            reader,
            f_id,
            f_owner_id,
            f_title,
            f_description,
            f_content,
            f_category,
            f_created_at_ts,
        })
    }

    /// Insert-or-replace semantics: deletes any existing document with the
    /// same `id` term before adding the new version, inside one commit, so
    /// re-indexing a changed document never produces duplicate hits.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_document(
        &self,
        id: &str,
        owner_id: &str,
        title: &str,
        description: &str,
        content: &str,
        category: &str,
        created_at_ts: i64,
    ) -> Result<(), AppError> {
        let writer = self.writer.lock();
        let id_term = Term::from_field_text(self.f_id, id);
        writer.delete_term(id_term);

        writer.add_document(doc!(
            self.f_id => id,
            self.f_owner_id => owner_id,
            self.f_title => title,
            self.f_description => description,
            self.f_content => content,
            self.f_category => category,
            self.f_created_at_ts => created_at_ts,
        ))?;

        Ok(())
    }

    pub fn delete_document(&self, id: &str) -> Result<(), AppError> {
        let writer = self.writer.lock();
        let id_term = Term::from_field_text(self.f_id, id);
        writer.delete_term(id_term);
        Ok(())
    }

    pub fn commit(&self) -> Result<(), AppError> {
        let mut writer = self.writer.lock();
        writer.commit()?;
        Ok(())
    }

    pub fn document_count(&self) -> Result<u64, AppError> {
        let searcher = self.reader.searcher();
        Ok(searcher.num_docs())
    }

    fn build_query(&self, q: &SearchQuery) -> Result<Box<dyn Query>, AppError> {
        let mut parser = QueryParser::for_index(
            &self.index,
            vec![self.f_title, self.f_description, self.f_content],
        );
        parser.set_field_boost(self.f_title, 3.0);
        parser.set_field_boost(self.f_description, 1.5);
        parser.set_field_boost(self.f_content, 1.0);

        let text_query: Box<dyn Query> = if q.text.trim().is_empty() {
            Box::new(AllQuery)
        } else {
            parser
                .parse_query(&q.text)
                .map_err(|e| AppError::QueryParse(e.to_string()))?
        };

        let mut clauses: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, text_query)];

        if let Some(owner) = &q.owner_id {
            let term = Term::from_field_text(self.f_owner_id, owner);
            clauses.push((
                Occur::Must,
                Box::new(TermQuery::new(term, IndexRecordOption::Basic)),
            ));
        }

        if let Some(category) = &q.category {
            let term = Term::from_field_text(self.f_category, category);
            clauses.push((
                Occur::Must,
                Box::new(TermQuery::new(term, IndexRecordOption::Basic)),
            ));
        }

        if q.created_after_ts.is_some() || q.created_before_ts.is_some() {
            let lower = q.created_after_ts.unwrap_or(i64::MIN);
            let upper = q.created_before_ts.unwrap_or(i64::MAX);
            clauses.push((
                Occur::Must,
                Box::new(RangeQuery::new_i64(
                    self.f_created_at_ts,
                    lower..upper.saturating_add(1),
                )),
            ));
        }

        Ok(Box::new(BooleanQuery::new(clauses)))
    }

    pub fn search(&self, q: &SearchQuery) -> Result<(Vec<SearchHit>, usize), AppError> {
        let searcher = self.reader.searcher();
        let query = self.build_query(q)?;

        let limit = q.limit.max(1);
        let offset = q.offset;

        let top_docs = searcher.search(&query, &TopDocs::with_limit(limit).and_offset(offset))?;
        // A second, cheap count-only pass gives an accurate total for
        // pagination without materializing every matching document.
        let total = searcher.search(&query, &tantivy::collector::Count)?;

        // Snippet generators highlight matched terms in context. They are
        // skipped for an empty/AllQuery search, where there is nothing
        // meaningful to highlight.
        let title_gen = if q.text.trim().is_empty() {
            None
        } else {
            SnippetGenerator::create(&searcher, &*query, self.f_title).ok()
        };
        let desc_gen = if q.text.trim().is_empty() {
            None
        } else {
            SnippetGenerator::create(&searcher, &*query, self.f_description).ok()
        };

        let mut hits = Vec::with_capacity(top_docs.len());
        for (score, doc_address) in top_docs {
            let retrieved: TantivyDocument = searcher.doc(doc_address)?;
            let mut hit = self.to_hit(&retrieved, score);

            if let Some(gen) = &title_gen {
                let snippet = gen.snippet_from_doc(&retrieved);
                if !snippet.fragment().is_empty() && !snippet.highlighted().is_empty() {
                    hit.title_snippet = Some(snippet.to_html());
                }
            }
            if let Some(gen) = &desc_gen {
                let snippet = gen.snippet_from_doc(&retrieved);
                if !snippet.fragment().is_empty() && !snippet.highlighted().is_empty() {
                    hit.description_snippet = Some(snippet.to_html());
                }
            }

            hits.push(hit);
        }

        Ok((hits, total))
    }

    fn to_hit(&self, doc: &TantivyDocument, score: f32) -> SearchHit {
        use tantivy::schema::Value;

        let get_text = |field: Field| -> String {
            doc.get_first(field)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };

        SearchHit {
            id: get_text(self.f_id),
            owner_id: get_text(self.f_owner_id),
            title: get_text(self.f_title),
            description: get_text(self.f_description),
            category: get_text(self.f_category),
            score,
            title_snippet: None,
            description_snippet: None,
        }
    }
}

pub type SharedIndex = Arc<SearchIndex>;
