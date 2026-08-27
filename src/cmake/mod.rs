//! Operations on a configured `CMake` build tree.

mod file_api;
mod process;

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use crate::cancellation::Cancellation;
use crate::error::Error;

/// The cache file marking a configured build tree.
pub const CACHE_FILE: &str = "CMakeCache.txt";
const API_DIRECTORY: &str = ".cmake/api/v1";
const CLIENT_NAME: &str = "client-cmake-ls";
const QUERY_FILES: [&str; 2] = ["cmakeFiles-v1", "codemodel-v2"];

/// A buildable target reported by the `CMake` File API.
#[derive(Debug)]
pub struct Target {
    /// The target name accepted by `cmake --build --target`.
    pub name: String,
    /// A human-readable description derived from the target type.
    pub description: String,
}

/// A handle to a `CMake` build tree.
pub struct BuildTree<'a> {
    build_dir: &'a Path,
}

impl<'a> BuildTree<'a> {
    /// Create a handle for the build tree at `build_dir`.
    pub const fn new(build_dir: &'a Path) -> Self {
        Self { build_dir }
    }

    /// Query the build tree for its sorted, unique buildable targets.
    pub fn targets(
        &self,
        refresh: bool,
        cancellation: &Cancellation,
    ) -> Result<Vec<Target>, Error> {
        self.prepare_query()?;
        cancellation.checkpoint()?;

        if !refresh {
            match self.read_fresh_targets(cancellation) {
                Ok(Some(targets)) => return Ok(targets),
                Err(error) if error.is_interrupted() => return Err(error),
                Ok(None) | Err(_) => {}
            }
        }

        self.configure(cancellation)?;
        self.read_targets(cancellation)
    }

    /// The directory holding the File API replies for this build tree.
    fn reply_dir(&self) -> PathBuf {
        self.build_dir.join(API_DIRECTORY).join("reply")
    }

    /// Build a closure reporting a failed operation on the build directory.
    fn build_dir_error(&self, action: &'static str) -> impl Fn(io::Error) -> Error {
        move |source| Error::io(action, self.build_dir.to_path_buf(), source)
    }

    fn invalid_build_directory(&self, reason: &'static str) -> Error {
        Error::InvalidBuildDirectory {
            path: self.build_dir.to_path_buf(),
            reason,
        }
    }

    fn prepare_query(&self) -> Result<(), Error> {
        let metadata = fs::metadata(self.build_dir)
            .map_err(self.build_dir_error("inspect build directory"))?;

        if !metadata.is_dir() {
            return Err(self.invalid_build_directory("path is not a directory"));
        }

        let cache_path = self.build_dir.join(CACHE_FILE);
        let cache_metadata = fs::metadata(&cache_path).map_err(|source| {
            if source.kind() == io::ErrorKind::NotFound {
                self.invalid_build_directory(
                    "CMakeCache.txt is missing; configure the build tree first",
                )
            } else {
                Error::io("inspect CMake cache", cache_path.clone(), source)
            }
        })?;

        if !cache_metadata.is_file() {
            return Err(self.invalid_build_directory("CMakeCache.txt is not a regular file"));
        }

        let query_dir = self
            .build_dir
            .join(API_DIRECTORY)
            .join("query")
            .join(CLIENT_NAME);

        fs::create_dir_all(&query_dir).map_err(|source| {
            Error::io("create File API query directory", query_dir.clone(), source)
        })?;
        for query_file in QUERY_FILES {
            let query_path = query_dir.join(query_file);
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&query_path)
                .map_err(|source| Error::io("write File API query", query_path, source))?;
        }

        Ok(())
    }
}
