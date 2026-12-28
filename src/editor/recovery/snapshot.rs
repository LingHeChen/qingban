//! Only immutable document states cross the worker boundary. In particular,
//! native PDF handles and GUI state must stay on the foreground thread.
use super::*;
use qingban::recovery::PdfDraft;
use std::{
    fs,
    io::{BufReader, BufWriter, Write},
};
use store::{Base, Blob, Prepared};

enum Document {
    File(Box<dyn FnOnce() -> Result<Vec<u8>> + Send>),
    Sheet(Box<Book>, Option<Blob>),
}

pub(super) struct Capture {
    label: String,
    original: Option<PathBuf>,
    kind: Kind,
    document: Document,
}

pub(super) struct Pending {
    pub files: Prepared,
    pub base: Option<RecoveryBase>,
}

impl Capture {
    pub fn new(tab: &Tab, live: &Live) -> Result<Self> {
        let body = &tab.states[tab.at].body;
        let document = match body {
            Body::Word(doc) => {
                let doc = doc.clone();
                Document::File(Box::new(move || doc.bytes()))
            }
            Body::Slides(doc) => {
                let doc = doc.clone();
                Document::File(Box::new(move || doc.bytes()))
            }
            Body::Markdown(doc) => {
                let mut doc = doc.clone();
                Document::File(Box::new(move || {
                    // A GBK document can contain newly typed characters that
                    // have no legacy encoding. Keep these in a UTF-8 recovery
                    // copy without changing the encoding of the live tab.
                    let data = match doc.bytes() {
                        Err(_) if doc.encoding() == "GBK" => {
                            doc.utf8();
                            let mut data = vec![0xef, 0xbb, 0xbf];
                            data.extend(doc.bytes()?);
                            data
                        }
                        result => result?,
                    };
                    let reopened = qingban::markdown::Markdown::read(data.clone())?;
                    ensure!(
                        reopened.text == doc.text,
                        "备份文字校验失败，请另存为 UTF-8"
                    );
                    Ok(data)
                }))
            }
            Body::Pdf(doc) => {
                let draft = PdfDraft::capture(doc)?;
                Document::File(Box::new(move || draft.bytes()))
            }
            Body::Sheet(book) => {
                let mut book = Box::new(book.clone());
                if book.sheets.get(tab.view.index).is_some_and(|s| !s.hidden) {
                    book.active = tab.view.index;
                }
                let reuse = live
                    .base
                    .as_ref()
                    .filter(|old| book.recovery_base().is_some_and(|new| old.same_as(&new)))
                    .and_then(|_| live.record.as_ref()?.base.clone());
                Document::Sheet(book, reuse)
            }
        };
        Ok(Self {
            original: tab.path.clone().or_else(|| tab.recovery_origin.clone()),
            label: tab.name.clone(),
            kind: body.kind(),
            document,
        })
    }

    pub fn stage(self, lease: &Lease) -> Result<Pending> {
        let ext = self.kind.ext();
        let (payload, base, identity) = match self.document {
            Document::Sheet(book, reuse) => {
                if let Some(identity) = book.recovery_base() {
                    let base = if let Some(blob) = reuse.filter(|b| b.path(lease).is_ok()) {
                        Base::Reuse(blob)
                    } else {
                        let mut f = lease.temporary(ext)?;
                        book.write_recovery_base(f.as_file_mut())?;
                        f.as_file().sync_all()?;
                        Base::New(f)
                    };
                    let mut edits = lease.temporary("changes")?;
                    book.write_recovery_edits(BufWriter::new(&mut edits))?;
                    (edits, Some(base), Some(identity))
                } else {
                    let mut f = lease.temporary(ext)?;
                    book.write_file(f.as_file_mut())?;
                    if !book.is_large() {
                        Book::open(f.path(), &Default::default())
                            .context("无法重新打开工作簿备份")?;
                    }
                    (f, None, None)
                }
            }
            Document::File(encode) => {
                let mut f = lease.temporary(ext)?;
                let data = encode()?;
                f.write_all(&data)?;
                if self.kind != Kind::Markdown {
                    Body::read(self.kind, data).context("无法重新打开备份")?;
                }
                (f, None, None)
            }
        };
        payload.as_file().sync_all()?;
        let files = Prepared::stage(lease, self.label, self.original, payload, base)?;
        Ok(Pending {
            files,
            base: identity,
        })
    }
}

pub(super) enum Restored {
    Sheet(Box<Book>),
    File(Kind, Vec<u8>),
}

impl Restored {
    pub fn read(lease: &Lease, record: &Record) -> Result<Self> {
        let kind = record.kind()?;
        let path = record.payload.verify(lease)?;
        if matches!(kind, Kind::Sheet | Kind::Csv) {
            let book = if let Some(base) = &record.base {
                let book = Book::open(&base.verify(lease)?, &Default::default())?;
                book.with_recovery_edits(BufReader::new(fs::File::open(path)?))?
            } else {
                Book::open(&path, &Default::default())?
            };
            Ok(Self::Sheet(Box::new(book)))
        } else {
            Ok(Self::File(kind, fs::read(path)?))
        }
    }
    pub fn body(self) -> Result<Body> {
        match self {
            Self::Sheet(book) => Ok(Body::Sheet(*book)),
            Self::File(k, bytes) => Body::read(k, bytes),
        }
    }
}
