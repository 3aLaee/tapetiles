use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use tapetiles_core::layout::MANIFEST_FILE;
use tapetiles_read::Dataset;

use super::http::{Body, Reply, Request};
use super::range::{self, Wanted};
use crate::text::one_line;

const METHODS: &str = "GET, HEAD, OPTIONS";

/// Everything that can be requested: the manifest and the files it lists.
///
/// Requests are looked up here and never turned into file paths, so no request can reach any
/// other file.
pub struct Site {
    folder: PathBuf,
    resources: HashMap<String, Resource>,
}

struct Resource {
    content: Content,
    bytes: u64,
    etag: String,
}

enum Content {
    /// The manifest as it was at the start. A changed one may list files this server does not know.
    Manifest(Vec<u8>),
    File(PathBuf),
}

impl Site {
    pub fn new(dataset: &Dataset) -> Result<Self> {
        let folder = fs::canonicalize(dataset.folder())
            .with_context(|| format!("cannot open {}", dataset.folder().display()))?;
        let bytes = dataset.manifest_bytes();
        let manifest = Resource {
            content: Content::Manifest(bytes.to_vec()),
            bytes: bytes.len() as u64,
            etag: format!("\"{:x}\"", Sha256::digest(bytes)),
        };
        let mut resources = HashMap::from([(MANIFEST_FILE.to_owned(), manifest)]);

        let manifest = dataset.manifest();
        let levels = manifest.levels.iter().flat_map(|level| &level.files);
        let bins = manifest.bins.iter().flat_map(|bins| &bins.files);
        for file in manifest.trades.files.iter().chain(levels).chain(bins) {
            resources.insert(
                file.path.clone(),
                Resource {
                    content: Content::File(dataset.path_of(file)),
                    bytes: file.bytes,
                    // Safe in a header, because opening the dataset checked that it is hex.
                    etag: format!("\"{}\"", file.sha256),
                },
            );
        }
        Ok(Self { folder, resources })
    }

    pub fn reply(&self, request: &Request) -> Reply {
        self.answer(request)
            .with("Access-Control-Allow-Origin", "*")
            .with(
                "Access-Control-Expose-Headers",
                "Accept-Ranges, Content-Length, Content-Range, ETag",
            )
    }

    fn answer(&self, request: &Request) -> Reply {
        let is_get = match request.method.as_str() {
            "GET" => true,
            "HEAD" => false,
            "OPTIONS" => {
                return Reply::text("200 OK", "")
                    .with("Allow", METHODS)
                    .with("Access-Control-Allow-Methods", METHODS)
                    .with(
                        "Access-Control-Allow-Headers",
                        "Range, If-Range, If-None-Match",
                    )
                    .with("Access-Control-Max-Age", "86400");
            }
            _ => {
                let message = "Only GET, HEAD and OPTIONS are supported\n";
                return Reply::text("405 Method Not Allowed", message).with("Allow", METHODS);
            }
        };
        let path = request.target.split('?').next().unwrap_or_default();
        let resource = path
            .strip_prefix('/')
            .and_then(|path| self.resources.get(path));
        let Some(resource) = resource else {
            return Reply::text("404 Not Found", "The dataset has no such file\n");
        };

        let known = request.header("If-None-Match");
        if known.is_some_and(|tags| matches_any(tags, &resource.etag)) {
            return resource.describe(Reply::new("304 Not Modified", None, resource.bytes));
        }
        let wanted = match request.header("Range") {
            // A range of an older version must not be mixed with this one.
            Some(range)
                if is_get
                    && request
                        .header("If-Range")
                        .is_none_or(|tag| tag == resource.etag) =>
            {
                range::parse(range, resource.bytes)
            }
            _ => Wanted::Everything,
        };
        let (status, part) = match &wanted {
            Wanted::Everything => ("200 OK", 0..resource.bytes),
            Wanted::Part(part) => ("206 Partial Content", part.clone()),
            Wanted::Nothing => {
                let message = "The range is outside the file\n";
                return Reply::text("416 Range Not Satisfiable", message)
                    .with("Content-Range", format!("bytes */{}", resource.bytes));
            }
        };
        let body = match self.open(path, resource, part.start) {
            Ok(body) => body,
            Err(error) => {
                let error = one_line(&format!("{error:#}"));
                eprintln!("{error}");
                return Reply::text("500 Internal Server Error", format!("{error}\n"));
            }
        };
        let length = part.end - part.start;
        let reply = resource.describe(Reply::new(
            status,
            Some(Box::new(body.take(length))),
            length,
        ));
        if matches!(wanted, Wanted::Part(_)) {
            let range = format!("bytes {}-{}/{}", part.start, part.end - 1, resource.bytes);
            return reply.with("Content-Range", range);
        }
        reply
    }

    fn open(&self, name: &str, resource: &Resource, start: u64) -> Result<Body> {
        let path = match &resource.content {
            Content::Manifest(bytes) => {
                let mut body = Cursor::new(bytes.clone());
                body.set_position(start);
                return Ok(Box::new(body));
            }
            Content::File(path) => path,
        };
        let read = || format!("cannot read {name}");
        // A dataset from elsewhere could hold a link to a private file.
        let target = fs::canonicalize(path).with_context(read)?;
        ensure!(
            target.starts_with(&self.folder),
            "{name} is a link to a file outside the dataset"
        );
        let mut file = File::open(target).with_context(read)?;
        let bytes = file.metadata().with_context(read)?.len();
        ensure!(
            bytes == resource.bytes,
            "{name} is {bytes} bytes but the manifest says {}",
            resource.bytes
        );
        file.seek(SeekFrom::Start(start)).with_context(read)?;
        Ok(Box::new(file))
    }
}

impl Resource {
    fn describe(&self, reply: Reply) -> Reply {
        let (content_type, cache) = match self.content {
            Content::Manifest(_) => ("application/json", "no-cache"),
            // The name of a data file changes with its content.
            Content::File(_) => (
                "application/vnd.apache.parquet",
                "public, max-age=31536000, immutable",
            ),
        };
        reply
            .with("Content-Type", content_type)
            .with("Cache-Control", cache)
            .with("ETag", self.etag.clone())
            .with("Accept-Ranges", "bytes")
    }
}

fn matches_any(tags: &str, etag: &str) -> bool {
    tags.split(',')
        .map(str::trim)
        .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag)
}
