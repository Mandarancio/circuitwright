//! The Language Server Protocol, for editors that are not this project's
//! own: `circuitwright-cli lsp` speaks it over standard input and output.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use cw_lang::{Severity, format};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types::notification::{self, Notification as _};
use lsp_types::request::{self, Request as _};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionList, CompletionOptions, CompletionParams, CompletionResponse,
    CompletionTextEdit, Diagnostic, DiagnosticSeverity, DidChangeTextDocumentParams, NumberOrString,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentFormattingParams,
    DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams, DocumentSymbol,
    DocumentSymbolParams, DocumentSymbolResponse, GotoDefinitionParams, GotoDefinitionResponse,
    HoverContents, HoverParams, HoverProviderCapability, InitializeParams, Location,
    MarkupContent, MarkupKind, OneOf, Position, PrepareRenameResponse, PublishDiagnosticsParams,
    Range, ReferenceParams, RenameOptions, RenameParams, ServerCapabilities, SymbolKind,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Url,
    WorkspaceEdit,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::complete::Sort;
use crate::describe::Entry;
use crate::index::Kind;
use crate::project::{Place, Project, clean, code_files, root_of, same_file};
use crate::{references, rename};

/// How long to wait for more typing before looking for problems.
const PAUSE: Duration = Duration::from_millis(150);

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

/// Serves the editor at the other end of standard input and output, until
/// it is done.
pub fn stdio() -> Result<(), Failure> {
    let (connection, threads) = Connection::stdio();
    serve(&connection)?;
    // The writer ends when nothing can be sent any more.
    drop(connection);
    threads.join()?;
    Ok(())
}

/// Serves the editor at the other end of `connection`.
pub fn serve(connection: &Connection) -> Result<(), Failure> {
    let (id, params) = connection.initialize_start()?;
    let params: InitializeParams = serde_json::from_value(params)?;
    let info = json!({ "name": "circuitwright", "version": env!("CARGO_PKG_VERSION") });
    let answer = json!({ "capabilities": capabilities(), "serverInfo": info });
    connection.initialize_finish(id, answer)?;

    #[allow(deprecated)]
    let root = params
        .workspace_folders
        .and_then(|folders| folders.into_iter().next())
        .map(|folder| folder.uri)
        .or(params.root_uri)
        .and_then(|uri| uri.to_file_path().ok());
    let mut server = Server { top: root, ..Server::default() };
    loop {
        // Problems are looked for once the editor is quiet.
        let message = if server.changed {
            match connection.receiver.recv_timeout(PAUSE) {
                Ok(message) => message,
                Err(error) if error.is_timeout() => {
                    server.changed = false;
                    for params in server.diagnostics() {
                        let method = notification::PublishDiagnostics::METHOD.into();
                        let told = Notification::new(method, params);
                        connection.sender.send(Message::Notification(told))?;
                    }
                    continue;
                }
                Err(_) => return Ok(()),
            }
        } else {
            match connection.receiver.recv() {
                Ok(message) => message,
                Err(_) => return Ok(()),
            }
        };
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    return Ok(());
                }
                connection.sender.send(Message::Response(server.answer(request)))?;
            }
            Message::Notification(note) => server.note(note),
            Message::Response(_) => {}
        }
    }
}

fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".into(), "\"".into()]),
            ..CompletionOptions::default()
        }),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })),
        ..ServerCapabilities::default()
    }
}

#[derive(Default)]
struct Server {
    /// The folder the editor has open.
    top: Option<PathBuf>,
    /// The texts of the files open in the editor.
    open: HashMap<PathBuf, String>,
    /// The entry of the design each file was last found in. Looking for it
    /// reads the whole folder, so it stands until a file is opened or saved.
    entries: HashMap<PathBuf, PathBuf>,
    changed: bool,
    /// The files with problems the editor has been told of.
    told: HashSet<PathBuf>,
}

impl Server {
    // ----------------------------------------------------------- files

    fn unsaved(&self, path: &Path) -> Option<String> {
        let clean = clean(path);
        self.open.get(&clean).cloned().or_else(|| {
            let mut open = self.open.iter();
            open.find(|(open, _)| same_file(open, path)).map(|(_, text)| text.clone())
        })
    }

    fn root(&self, path: &Path) -> PathBuf {
        root_of(path, self.top.as_deref())
    }

    /// The design a file is in: the last one it was found in, or else one
    /// that imports it, or else its own.
    fn project(&mut self, path: &Path) -> Project {
        let root = self.root(path);
        let unsaved = |path: &Path| self.unsaved(path);
        let open = |entry: &Path| Project::open(entry, &root, &unsaved);
        let last = self.entries.get(path).map(|entry| open(entry)).filter(|project| project.file(path).is_some());
        let found = last.unwrap_or_else(|| {
            let others = code_files(&root).into_iter().filter(|file| !same_file(file, path));
            let mut projects = others.map(|entry| open(&entry));
            projects.find(|project| project.file(path).is_some()).unwrap_or_else(|| open(path))
        });
        self.entries.insert(path.to_path_buf(), clean(&found.files.files[0]));
        found
    }

    /// The problems of all designs that are open, and that those of before
    /// are gone.
    fn diagnostics(&mut self) -> Vec<PublishDiagnosticsParams> {
        let mut found: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
        let mut done: HashSet<PathBuf> = HashSet::new();
        let mut open: Vec<PathBuf> = self.open.keys().cloned().collect();
        open.sort();
        for path in open {
            found.entry(path.clone()).or_default();
            let project = self.project(&path);
            if !done.insert(clean(&project.files.files[0])) {
                continue;
            }
            for problem in project.problems() {
                let Some(place) = project.place(problem.span) else { continue };
                let severity = match problem.severity {
                    Severity::Error => DiagnosticSeverity::ERROR,
                    Severity::Warning => DiagnosticSeverity::WARNING,
                };
                let text = project.text(problem.span.file);
                found.entry(place.path).or_default().push(Diagnostic {
                    range: range(text, place.start, place.end),
                    severity: Some(severity),
                    source: Some("circuitwright".into()),
                    code: problem.rule.map(NumberOrString::String),
                    message: problem.message,
                    ..Diagnostic::default()
                });
            }
        }
        for path in std::mem::take(&mut self.told) {
            found.entry(path).or_default();
        }
        let sound = |found: &(&PathBuf, &Vec<Diagnostic>)| !found.1.is_empty();
        self.told = found.iter().filter(sound).map(|(path, _)| path.clone()).collect();
        let told = found.into_iter().filter_map(|(path, diagnostics)| {
            let uri = Url::from_file_path(path).ok()?;
            Some(PublishDiagnosticsParams { uri, diagnostics, version: None })
        });
        told.collect()
    }

    fn note(&mut self, note: Notification) {
        match note.method.as_str() {
            notification::DidOpenTextDocument::METHOD => {
                if let Ok(params) = parsed::<DidOpenTextDocumentParams>(note.params)
                    && let Ok(path) = params.text_document.uri.to_file_path()
                {
                    self.open.insert(clean(&path), params.text_document.text);
                    // It may be what another file is a part of.
                    self.entries.clear();
                }
            }
            notification::DidChangeTextDocument::METHOD => {
                if let Ok(mut params) = parsed::<DidChangeTextDocumentParams>(note.params)
                    && let Ok(path) = params.text_document.uri.to_file_path()
                    && let Some(change) = params.content_changes.pop()
                {
                    self.open.insert(clean(&path), change.text);
                }
            }
            notification::DidCloseTextDocument::METHOD => {
                if let Ok(params) = parsed::<DidCloseTextDocumentParams>(note.params)
                    && let Ok(path) = params.text_document.uri.to_file_path()
                {
                    self.open.remove(&clean(&path));
                }
            }
            // Other files may have changed too.
            notification::DidSaveTextDocument::METHOD
            | notification::DidChangeWatchedFiles::METHOD => self.entries.clear(),
            _ => return,
        }
        self.changed = true;
    }

    // -------------------------------------------------------- requests

    fn answer(&mut self, request: Request) -> Response {
        let Request { id, method, params } = request;
        let answer = match method.as_str() {
            request::Completion::METHOD => parsed(params).map(|params| self.completion(params)),
            request::HoverRequest::METHOD => parsed(params).map(|params| self.hover(params)),
            request::GotoDefinition::METHOD => parsed(params).map(|params| self.definition(params)),
            request::References::METHOD => parsed(params).map(|params| self.references(params)),
            request::DocumentHighlightRequest::METHOD => {
                parsed(params).map(|params| self.highlight(params))
            }
            request::DocumentSymbolRequest::METHOD => {
                parsed(params).map(|params| self.symbols(params))
            }
            request::Formatting::METHOD => parsed(params).map(|params| self.format(params)),
            request::PrepareRenameRequest::METHOD => {
                parsed(params).and_then(|params| self.prepare_rename(params))
            }
            request::Rename::METHOD => parsed(params).and_then(|params| self.rename(params)),
            _ => {
                let message = format!("circuitwright-cli does not know {method}");
                return Response::new_err(id, ErrorCode::MethodNotFound as i32, message);
            }
        };
        match answer {
            Ok(answer) => Response::new_ok(id, answer),
            Err(message) => Response::new_err(id, ErrorCode::RequestFailed as i32, message),
        }
    }

    /// The design, the file's number and the offset a request is about.
    fn at(&mut self, params: &TextDocumentPositionParams) -> Option<(Project, u32, usize)> {
        let path = clean(&params.text_document.uri.to_file_path().ok()?);
        let project = self.project(&path);
        let file = project.file(&path)?;
        let offset = offset(project.text(file), params.position);
        Some((project, file, offset))
    }

    /// A place in a file that may not be in the design at hand.
    fn location(&self, place: &Place) -> Option<Location> {
        let text = self.unsaved(&place.path).or_else(|| std::fs::read_to_string(&place.path).ok())?;
        let uri = Url::from_file_path(&place.path).ok()?;
        Some(Location { uri, range: range(&text, place.start, place.end) })
    }

    fn completion(&mut self, params: CompletionParams) -> Value {
        let Some((project, file, offset)) = self.at(&params.text_document_position) else {
            return Value::Null;
        };
        let text = project.text(file);
        let (start, found) = project.complete(file, text, offset);
        let place = range(text, start, offset);
        // Editors look for what is typed in the label. The parts of a library
        // are found by other words too, and there are more than are sent.
        let library = found.iter().any(|completion| completion.sort == Sort::Library);
        let typed = text[start..offset].to_string();
        let items = found.into_iter().enumerate().map(|(index, completion)| CompletionItem {
            kind: Some(match completion.sort {
                Sort::Name(kind) => completion_kind(kind),
                Sort::Builtin => CompletionItemKind::CLASS,
                Sort::Keyword => CompletionItemKind::KEYWORD,
                Sort::Property => CompletionItemKind::PROPERTY,
                Sort::File => CompletionItemKind::FILE,
                Sort::Library => CompletionItemKind::MODULE,
            }),
            detail: Some(completion.detail).filter(|detail| !detail.is_empty()),
            filter_text: (completion.sort == Sort::Library).then(|| typed.clone()),
            // In the order they are here, not by the alphabet.
            sort_text: Some(format!("{index:04}")),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range: place,
                new_text: completion.label.clone(),
            })),
            label: completion.label,
            ..CompletionItem::default()
        });
        let items: Vec<CompletionItem> = items.collect();
        match library {
            true => json!(CompletionResponse::List(CompletionList { is_incomplete: true, items })),
            false => json!(CompletionResponse::Array(items)),
        }
    }

    fn hover(&mut self, params: HoverParams) -> Value {
        let at = self.at(&params.text_document_position_params);
        let hover = at.and_then(|(project, file, offset)| {
            let hover = project.hover(file, offset)?;
            let range = range(project.text(file), hover.span.start, hover.span.end);
            let value = hover.text;
            let contents = HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value });
            Some(lsp_types::Hover { contents, range: Some(range) })
        });
        json!(hover)
    }

    fn definition(&mut self, params: GotoDefinitionParams) -> Value {
        let at = self.at(&params.text_document_position_params);
        let place = at.and_then(|(project, file, offset)| project.definition(file, offset));
        json!(place.and_then(|place| self.location(&place)).map(GotoDefinitionResponse::Scalar))
    }

    fn references(&mut self, params: ReferenceParams) -> Value {
        let position = params.text_document_position;
        let Some((project, file, offset)) = self.at(&position) else { return Value::Null };
        let Some(path) = project.files.files.get(file as usize).map(|path| clean(path)) else {
            return Value::Null;
        };
        let mut places = references(&self.root(&path), &path, offset, &|path| self.unsaved(path));
        if !params.context.include_declaration {
            let own = project.definition(file, offset);
            places.retain(|place| Some(place) != own.as_ref());
        }
        json!(places.iter().filter_map(|place| self.location(place)).collect::<Vec<_>>())
    }

    fn highlight(&mut self, params: DocumentHighlightParams) -> Value {
        let at = self.at(&params.text_document_position_params);
        let Some((project, file, offset)) = at else { return Value::Null };
        let Some(used) = project.index.at(file, offset) else { return json!([]) };
        let text = project.text(file);
        let same = project.index.uses_of(&used.target).into_iter();
        let here = same.filter(|used| used.span.file == file).map(|used| DocumentHighlight {
            range: range(text, used.span.start, used.span.end),
            kind: Some(match used.definition {
                true => DocumentHighlightKind::WRITE,
                false => DocumentHighlightKind::READ,
            }),
        });
        json!(here.collect::<Vec<_>>())
    }

    fn symbols(&mut self, params: DocumentSymbolParams) -> Value {
        let start = Position::default();
        let at = TextDocumentPositionParams { text_document: params.text_document, position: start };
        let Some((project, file, _)) = self.at(&at) else { return Value::Null };
        let text = project.text(file);
        let entries = project.outline(file).into_iter().map(|entry| symbol(text, entry));
        json!(DocumentSymbolResponse::Nested(entries.collect()))
    }

    fn format(&mut self, params: DocumentFormattingParams) -> Value {
        let path = params.text_document.uri.to_file_path().unwrap_or_default();
        let Some(text) = self.unsaved(&path) else { return Value::Null };
        let new_text = format::format(&text);
        if new_text == text {
            return json!([]);
        }
        json!([TextEdit { range: range(&text, 0, text.len()), new_text }])
    }

    fn prepare_rename(&mut self, params: TextDocumentPositionParams) -> Result<Value, String> {
        let (project, file, offset) = self.at(&params).ok_or("There is no name here")?;
        let (placeholder, span) = rename::renamable(&project, file, offset)?;
        let range = range(project.text(file), span.start, span.end);
        Ok(json!(PrepareRenameResponse::RangeWithPlaceholder { range, placeholder }))
    }

    fn rename(&mut self, params: RenameParams) -> Result<Value, String> {
        let position = &params.text_document_position;
        let (project, file, offset) = self.at(position).ok_or("There is no name here")?;
        let path = clean(&project.files.files[file as usize]);
        let unsaved = |path: &Path| self.unsaved(path);
        let edits = rename::rename(&self.root(&path), &path, offset, &params.new_name, &unsaved)?;
        let mut changes = HashMap::new();
        for (path, edits) in edits {
            let text = unsaved(&path).or_else(|| std::fs::read_to_string(&path).ok());
            let (Some(text), Ok(uri)) = (text, Url::from_file_path(&path)) else { continue };
            let edits = edits.into_iter().map(|(start, end, new_text)| TextEdit {
                range: range(&text, start, end),
                new_text,
            });
            changes.insert(uri, edits.collect());
        }
        Ok(json!(WorkspaceEdit { changes: Some(changes), ..WorkspaceEdit::default() }))
    }
}

fn parsed<T: DeserializeOwned>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|error| error.to_string())
}

fn completion_kind(kind: Kind) -> CompletionItemKind {
    match kind {
        Kind::Part | Kind::Instance => CompletionItemKind::VARIABLE,
        Kind::Net | Kind::Supply | Kind::Ground | Kind::Alias => CompletionItemKind::REFERENCE,
        Kind::Port(_) | Kind::Pin => CompletionItemKind::FIELD,
        Kind::Circuit => CompletionItemKind::FUNCTION,
        Kind::PartKind => CompletionItemKind::CLASS,
        Kind::Param => CompletionItemKind::CONSTANT,
        Kind::Module => CompletionItemKind::MODULE,
    }
}

fn symbol(text: &str, entry: Entry) -> DocumentSymbol {
    let kind = match entry.kind {
        Some(Kind::Circuit) => SymbolKind::FUNCTION,
        Some(Kind::PartKind) => SymbolKind::CLASS,
        Some(Kind::Port(_) | Kind::Pin) => SymbolKind::FIELD,
        Some(Kind::Param | Kind::Supply | Kind::Ground) => SymbolKind::CONSTANT,
        Some(Kind::Module) => SymbolKind::MODULE,
        Some(Kind::Instance) => SymbolKind::OBJECT,
        Some(Kind::Part | Kind::Net | Kind::Alias) => SymbolKind::VARIABLE,
        None => SymbolKind::NAMESPACE,
    };
    let children: Vec<_> = entry.children.into_iter().map(|child| symbol(text, child)).collect();
    #[allow(deprecated)]
    DocumentSymbol {
        name: entry.name,
        detail: Some(entry.detail).filter(|detail| !detail.is_empty()),
        kind,
        tags: None,
        deprecated: None,
        range: range(text, entry.span.start, entry.span.end),
        selection_range: range(text, entry.name_span.start, entry.name_span.end),
        children: Some(children).filter(|children| !children.is_empty()),
    }
}

// ---------------------------------------------------------------- positions

/// The protocol counts lines from 0, and in them the 16-bit units of UTF-16.
fn position(text: &str, offset: usize) -> Position {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let start = before.rfind('\n').map_or(0, |end| end + 1);
    let line = before.matches('\n').count() as u32;
    Position { line, character: before[start..].encode_utf16().count() as u32 }
}

fn range(text: &str, start: usize, end: usize) -> Range {
    Range { start: position(text, start), end: position(text, end) }
}

fn offset(text: &str, position: Position) -> usize {
    let mut start = 0;
    for _ in 0..position.line {
        match text[start..].find('\n') {
            Some(end) => start += end + 1,
            None => return text.len(),
        }
    }
    let line = text[start..].split('\n').next().unwrap_or_default();
    let mut units = position.character as usize;
    for (at, c) in line.char_indices() {
        if units < c.len_utf16() {
            return start + at;
        }
        units -= c.len_utf16();
    }
    start + line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16() {
        let text = "a\nµ⚡𝄞x\n";
        let x = text.find('x').unwrap();
        assert_eq!(position(text, x), Position { line: 1, character: 4 });
        assert_eq!(offset(text, Position { line: 1, character: 4 }), x);
        assert_eq!(offset(text, Position { line: 1, character: 99 }), x + 1);
        assert_eq!(offset(text, Position { line: 9, character: 0 }), text.len());
    }
}
