//! Typed parsing for `CMake` File API codemodel replies.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::cancellation::Cancellation;
use crate::error::Error;

use super::{BuildTree, CLIENT_NAME, Target};

const CODEMODEL_REPLY: &str = "codemodel-v2";
const CMAKE_FILES_REPLY: &str = "cmakeFiles-v1";
const MAX_READ_ATTEMPTS: usize = 3;

#[derive(Debug, Deserialize)]
struct ReplyIndex {
    reply: ReplyQueries,
}

#[derive(Debug, Deserialize)]
struct ReplyQueries {
    #[serde(rename = "client-cmake-ls")]
    client: Option<ClientQueries>,
}

#[derive(Debug, Deserialize)]
struct ClientQueries {
    #[serde(rename = "cmakeFiles-v1")]
    cmake_files: Option<QueryResponse>,
    #[serde(rename = "codemodel-v2")]
    codemodel: Option<QueryResponse>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum QueryResponse {
    Reference(ReplyReference),
    Error(QueryError),
}

#[derive(Debug, Deserialize)]
struct QueryError {
    error: String,
}

#[derive(Debug, Deserialize)]
struct ReplyReference {
    kind: String,
    version: Version,
    #[serde(rename = "jsonFile")]
    json_file: PathBuf,
}

#[derive(Debug, Deserialize)]
struct Version {
    major: u64,
    minor: u64,
}

/// A File API object that identifies its own kind and version.
trait ReplyObject {
    /// The object kind expected in the reply.
    const KIND: &'static str;
    /// The object major version supported by this crate.
    const MAJOR_VERSION: u64;

    fn kind(&self) -> &str;
    fn version(&self) -> &Version;
}

#[derive(Debug, Deserialize)]
struct Codemodel {
    kind: String,
    version: Version,
    configurations: Vec<Configuration>,
}

impl ReplyObject for Codemodel {
    const KIND: &'static str = "codemodel";
    const MAJOR_VERSION: u64 = 2;

    fn kind(&self) -> &str {
        &self.kind
    }

    fn version(&self) -> &Version {
        &self.version
    }
}

#[derive(Debug, Deserialize)]
struct Configuration {
    targets: Vec<TargetReference>,
}

#[derive(Debug, Deserialize)]
struct TargetReference {
    name: String,
    #[serde(rename = "jsonFile")]
    json_file: PathBuf,
}

#[derive(Debug, Deserialize)]
struct TargetObject {
    name: String,
    #[serde(rename = "type")]
    target_type: String,
}

#[derive(Debug, Deserialize)]
struct CmakeFiles {
    kind: String,
    version: Version,
    paths: CmakeFilePaths,
    inputs: Vec<CmakeInput>,
}

impl ReplyObject for CmakeFiles {
    const KIND: &'static str = "cmakeFiles";
    const MAJOR_VERSION: u64 = 1;

    fn kind(&self) -> &str {
        &self.kind
    }

    fn version(&self) -> &Version {
        &self.version
    }
}

#[derive(Debug, Deserialize)]
struct CmakeFilePaths {
    source: PathBuf,
}

#[derive(Debug, Deserialize)]
struct CmakeInput {
    path: PathBuf,
}

impl BuildTree<'_> {
    /// Read target names when the latest File API reply is still current.
    pub(super) fn read_fresh_targets(
        &self,
        cancellation: &Cancellation,
    ) -> Result<Option<Vec<Target>>, Error> {
        retry_replaced_replies(|| self.read_fresh_targets_once(cancellation))
    }

    fn read_fresh_targets_once(
        &self,
        cancellation: &Cancellation,
    ) -> Result<Option<Vec<Target>>, Error> {
        let reply_dir = self.reply_dir();
        let index_path = latest_index(&reply_dir, cancellation)?;
        let index_modified = modified(&index_path, "inspect File API reply index")?;
        let index: ReplyIndex = read_json(&index_path, cancellation)?;
        let Some(client) = index.reply.client else {
            return Ok(None);
        };
        let targets =
            read_targets_from_response(&reply_dir, &index_path, client.codemodel, cancellation)?;
        let Some(cmake_files_response) = client.cmake_files else {
            return Ok(None);
        };
        let cmake_files: CmakeFiles = read_referenced_object(
            &reply_dir,
            &index_path,
            Some(cmake_files_response),
            CMAKE_FILES_REPLY,
            cancellation,
        )?;

        let verify_globs_path = self.build_dir.join("CMakeFiles/VerifyGlobs.cmake");
        if verify_globs_path
            .try_exists()
            .map_err(|source| Error::io("inspect CMake glob verifier", verify_globs_path, source))?
        {
            return Ok(None);
        }

        for input in cmake_files.inputs {
            cancellation.checkpoint()?;
            let input_path = if input.path.is_absolute() {
                input.path
            } else {
                cmake_files.paths.source.join(input.path)
            };

            if modified(&input_path, "inspect CMake input")? > index_modified {
                return Ok(None);
            }
        }

        Ok(Some(targets))
    }

    /// Read target names from the latest File API reply.
    pub(super) fn read_targets(&self, cancellation: &Cancellation) -> Result<Vec<Target>, Error> {
        retry_replaced_replies(|| self.read_targets_once(cancellation))
    }

    fn read_targets_once(&self, cancellation: &Cancellation) -> Result<Vec<Target>, Error> {
        let reply_dir = self.reply_dir();
        let index_path = latest_index(&reply_dir, cancellation)?;
        let index: ReplyIndex = read_json(&index_path, cancellation)?;

        let client = index.reply.client.ok_or_else(|| Error::FileApi {
            path: index_path.clone(),
            reason: format!("reply does not contain `{CLIENT_NAME}`"),
        })?;
        read_targets_from_response(&reply_dir, &index_path, client.codemodel, cancellation)
    }
}

/// Retry `read` while `CMake` replaces reply files that vanish mid-read.
fn retry_replaced_replies<T>(mut read: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    for attempt in 0..MAX_READ_ATTEMPTS {
        match read() {
            Err(error) if error.is_not_found() && attempt + 1 < MAX_READ_ATTEMPTS => {
                std::thread::yield_now();
            }
            result => return result,
        }
    }

    unreachable!("the bounded read loop always returns")
}

/// Follow an index reference and read the object it names, validating both ends.
fn read_referenced_object<T>(
    reply_dir: &Path,
    index_path: &Path,
    response: Option<QueryResponse>,
    query: &str,
    cancellation: &Cancellation,
) -> Result<T, Error>
where
    T: ReplyObject + for<'de> Deserialize<'de>,
{
    let response = response.ok_or_else(|| Error::FileApi {
        path: index_path.to_path_buf(),
        reason: format!("reply does not contain `{query}`"),
    })?;
    let reference = reply_reference(response, index_path, query)?;
    validate_version::<T>(reply_dir, &reference.kind, &reference.version)?;

    let object_path = resolve_reference(reply_dir, &reference.json_file)?;
    let object: T = read_json(&object_path, cancellation)?;
    validate_version::<T>(&object_path, object.kind(), object.version())?;

    Ok(object)
}

fn read_targets_from_response(
    reply_dir: &Path,
    index_path: &Path,
    response: Option<QueryResponse>,
    cancellation: &Cancellation,
) -> Result<Vec<Target>, Error> {
    let codemodel: Codemodel = read_referenced_object(
        reply_dir,
        index_path,
        response,
        CODEMODEL_REPLY,
        cancellation,
    )?;

    let mut targets = BTreeMap::new();
    for configuration in codemodel.configurations {
        cancellation.checkpoint()?;
        for reference in configuration.targets {
            cancellation.checkpoint()?;
            if targets.contains_key(&reference.name) {
                continue;
            }

            let target_path = resolve_reference(reply_dir, &reference.json_file)?;
            let target: TargetObject = read_json(&target_path, cancellation)?;
            if target.name != reference.name {
                return Err(Error::FileApi {
                    path: target_path,
                    reason: format!(
                        "target reference names `{}`, but target object names `{}`",
                        reference.name, target.name
                    ),
                });
            }

            targets.insert(
                reference.name.clone(),
                Target {
                    name: reference.name,
                    description: describe_target_type(&target.target_type),
                },
            );
        }
    }

    Ok(targets.into_values().collect())
}

fn describe_target_type(target_type: &str) -> String {
    match target_type {
        "EXECUTABLE" => "executable".to_owned(),
        "STATIC_LIBRARY" => "static library".to_owned(),
        "SHARED_LIBRARY" => "shared library".to_owned(),
        "MODULE_LIBRARY" => "module library".to_owned(),
        "OBJECT_LIBRARY" => "object library".to_owned(),
        "INTERFACE_LIBRARY" => "interface library".to_owned(),
        "UTILITY" => "utility target".to_owned(),
        other => other.to_ascii_lowercase().replace('_', " "),
    }
}

fn reply_reference(
    response: QueryResponse,
    index_path: &Path,
    query: &str,
) -> Result<ReplyReference, Error> {
    match response {
        QueryResponse::Reference(reference) => Ok(reference),
        QueryResponse::Error(error) => Err(Error::FileApi {
            path: index_path.to_path_buf(),
            reason: format!("CMake rejected the `{query}` query: {}", error.error),
        }),
    }
}

fn latest_index(reply_dir: &Path, cancellation: &Cancellation) -> Result<PathBuf, Error> {
    let entries = fs::read_dir(reply_dir)
        .map_err(|source| Error::io("read File API reply directory", reply_dir.into(), source))?;

    let mut latest = None;
    for entry in entries {
        cancellation.checkpoint()?;
        let entry = entry
            .map_err(|source| Error::io("read File API reply entry", reply_dir.into(), source))?;
        let name = entry.file_name();
        let Some(name_text) = name.to_str() else {
            continue;
        };
        let is_index = name_text.starts_with("index-")
            && Path::new(&name)
                .extension()
                .is_some_and(|extension| extension == "json");

        if is_index
            && latest
                .as_ref()
                .is_none_or(|current: &PathBuf| entry.path().file_name() > current.file_name())
        {
            latest = Some(entry.path());
        }
    }

    latest.ok_or_else(|| Error::FileApi {
        path: reply_dir.to_path_buf(),
        reason: "no reply index was produced; CMake 3.14 or newer is required".to_owned(),
    })
}

fn read_json<T>(path: &Path, cancellation: &Cancellation) -> Result<T, Error>
where
    T: for<'de> Deserialize<'de>,
{
    let file =
        File::open(path).map_err(|source| Error::io("read File API reply", path.into(), source))?;
    let reader = BufReader::new(InterruptibleReader::new(file, cancellation));

    serde_json::from_reader(reader).map_err(|source| {
        if source.io_error_kind() == Some(io::ErrorKind::Interrupted)
            && cancellation.interrupt_count() > 0
        {
            Error::Interrupted
        } else {
            Error::Json {
                path: path.to_path_buf(),
                source,
            }
        }
    })
}

fn modified(path: &Path, action: &'static str) -> Result<std::time::SystemTime, Error> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_err(|source| Error::io(action, path.to_path_buf(), source))
}

struct InterruptibleReader<'a, R> {
    inner: R,
    cancellation: &'a Cancellation,
}

impl<'a, R> InterruptibleReader<'a, R> {
    const fn new(inner: R, cancellation: &'a Cancellation) -> Self {
        Self {
            inner,
            cancellation,
        }
    }
}

impl<R> Read for InterruptibleReader<'_, R>
where
    R: Read,
{
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancellation.interrupt_count() > 0 {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation interrupted",
            ));
        }

        self.inner.read(buffer)
    }
}

fn validate_version<T>(path: &Path, kind: &str, version: &Version) -> Result<(), Error>
where
    T: ReplyObject,
{
    let expected_kind = T::KIND;
    let expected_major = T::MAJOR_VERSION;

    if kind != expected_kind {
        return Err(Error::FileApi {
            path: path.to_path_buf(),
            reason: format!("expected object kind `{expected_kind}`, found `{kind}`"),
        });
    }
    if version.major != expected_major {
        return Err(Error::FileApi {
            path: path.to_path_buf(),
            reason: format!(
                "expected {expected_kind} major version {expected_major}, found {}.{}",
                version.major, version.minor
            ),
        });
    }

    Ok(())
}

fn resolve_reference(reply_dir: &Path, reference: &Path) -> Result<PathBuf, Error> {
    let is_safe = !reference.as_os_str().is_empty()
        && !reference.is_absolute()
        && reference
            .components()
            .all(|component| matches!(component, Component::Normal(_)));

    if !is_safe {
        return Err(Error::FileApi {
            path: reply_dir.to_path_buf(),
            reason: format!(
                "reply contains an unsafe JSON file reference `{}`",
                reference.display()
            ),
        });
    }

    Ok(reply_dir.join(reference))
}

#[cfg(test)]
mod tests;
