//! Application errors.

use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;

use thiserror::Error;

/// Errors reported while querying a `CMake` build tree.
#[derive(Debug, Error)]
pub enum Error {
    /// A filesystem operation failed.
    #[error("failed to {action} `{}`: {source}", path.display())]
    Io {
        /// Description of the attempted operation.
        action: &'static str,
        /// Path involved in the operation.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// A path does not identify a usable configured build tree.
    #[error("invalid CMake build directory `{}`: {reason}", path.display())]
    InvalidBuildDirectory {
        /// Invalid path.
        path: PathBuf,
        /// Explanation of the validation failure.
        reason: &'static str,
    },

    /// `CMake` could not be launched.
    #[error("failed to run `cmake` for `{}`: {source}", path.display())]
    StartCmake {
        /// Build directory passed to `CMake`.
        path: PathBuf,
        /// Underlying process error.
        #[source]
        source: io::Error,
    },

    /// `CMake` completed unsuccessfully.
    #[error(
        "CMake configuration failed for `{}` with {status}{output}",
        path.display()
    )]
    CmakeFailed {
        /// Build directory passed to `CMake`.
        path: PathBuf,
        /// `CMake` process status.
        status: ExitStatus,
        /// Captured `CMake` output, formatted for display.
        output: String,
    },

    /// The interrupt handler could not be installed.
    #[error("failed to install Ctrl+C handler: {0}")]
    InstallInterruptHandler(#[source] ctrlc::Error),

    /// The operation was interrupted by the user.
    #[error("interrupted")]
    Interrupted,

    /// A JSON reply could not be decoded.
    #[error("failed to parse CMake File API reply `{}`: {source}", path.display())]
    Json {
        /// JSON file being decoded.
        path: PathBuf,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },

    /// The File API response is absent, unsupported, or inconsistent.
    #[error("invalid CMake File API response in `{}`: {reason}", path.display())]
    FileApi {
        /// Reply directory or file where the problem was found.
        path: PathBuf,
        /// Explanation of the invalid response.
        reason: String,
    },

    /// Writing the target list failed.
    #[error("failed to write target list to stdout: {0}")]
    WriteStdout(#[source] io::Error),

    /// Encoding the target list as CSV failed.
    #[error("failed to encode target list as CSV: {0}")]
    WriteCsv(#[source] csv::Error),
}

impl Error {
    /// Construct a path-aware I/O error.
    pub const fn io(action: &'static str, path: PathBuf, source: io::Error) -> Self {
        Self::Io {
            action,
            path,
            source,
        }
    }

    /// Construct a stdout error.
    pub const fn write_stdout(source: io::Error) -> Self {
        Self::WriteStdout(source)
    }

    /// Construct a CSV output error.
    pub const fn write_csv(source: csv::Error) -> Self {
        Self::WriteCsv(source)
    }

    /// Whether this error can result from `CMake` replacing reply files concurrently.
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Self::Io {
                source,
                action: _,
                path: _
            } if source.kind() == io::ErrorKind::NotFound
        )
    }

    /// Whether the operation was interrupted by the user.
    pub const fn is_interrupted(&self) -> bool {
        matches!(self, Self::Interrupted)
    }

    /// Whether the output consumer closed its pipe.
    pub fn is_broken_pipe(&self) -> bool {
        match self {
            Self::WriteStdout(source) => source.kind() == io::ErrorKind::BrokenPipe,
            Self::WriteCsv(source) => matches!(
                source.kind(),
                csv::ErrorKind::Io(source) if source.kind() == io::ErrorKind::BrokenPipe
            ),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::Error;

    #[test]
    fn recognizes_missing_reply_files() {
        let missing = Error::io(
            "read File API reply",
            PathBuf::from("reply/index.json"),
            io::Error::from(io::ErrorKind::NotFound),
        );
        let denied = Error::io(
            "read File API reply",
            PathBuf::from("reply/index.json"),
            io::Error::from(io::ErrorKind::PermissionDenied),
        );

        assert!(missing.is_not_found());
        assert!(!denied.is_not_found());
        assert!(!Error::Interrupted.is_not_found());
    }

    #[test]
    fn recognizes_interruptions() {
        assert!(Error::Interrupted.is_interrupted());
        assert!(!Error::write_stdout(io::Error::from(io::ErrorKind::BrokenPipe)).is_interrupted());
    }

    #[test]
    fn recognizes_closed_output_pipes() {
        let stdout = Error::write_stdout(io::Error::from(io::ErrorKind::BrokenPipe));
        let stdout_other = Error::write_stdout(io::Error::from(io::ErrorKind::WriteZero));
        let csv = Error::write_csv(csv::Error::from(io::Error::from(io::ErrorKind::BrokenPipe)));
        let csv_other =
            Error::write_csv(csv::Error::from(io::Error::from(io::ErrorKind::WriteZero)));

        assert!(stdout.is_broken_pipe());
        assert!(!stdout_other.is_broken_pipe());
        assert!(csv.is_broken_pipe());
        assert!(!csv_other.is_broken_pipe());
        assert!(!Error::Interrupted.is_broken_pipe());
    }

    #[test]
    fn describes_filesystem_and_build_directory_problems() {
        let io_error = Error::io(
            "inspect build directory",
            PathBuf::from("build"),
            io::Error::from(io::ErrorKind::NotFound),
        );
        let invalid = Error::InvalidBuildDirectory {
            path: PathBuf::from("build"),
            reason: "path is not a directory",
        };

        assert!(
            io_error
                .to_string()
                .starts_with("failed to inspect build directory `build`: ")
        );
        assert_eq!(
            invalid.to_string(),
            "invalid CMake build directory `build`: path is not a directory"
        );
    }

    #[test]
    fn describes_cmake_process_problems() {
        let start = Error::StartCmake {
            path: PathBuf::from("build"),
            source: io::Error::from(io::ErrorKind::NotFound),
        };

        assert!(
            start
                .to_string()
                .starts_with("failed to run `cmake` for `build`: ")
        );
    }

    #[cfg(unix)]
    #[test]
    fn describes_cmake_failures_with_captured_output() {
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 3"])
            .status()
            .expect("run shell");
        let failure = Error::CmakeFailed {
            path: PathBuf::from("build"),
            status,
            output: "\nCMake stderr:\nboom".to_owned(),
        };
        let message = failure.to_string();

        assert!(message.starts_with("CMake configuration failed for `build` with "));
        assert!(message.ends_with("\nCMake stderr:\nboom"));
    }

    #[test]
    fn describes_reply_parsing_problems() {
        let json = Error::Json {
            path: PathBuf::from("reply/index.json"),
            source: serde_json::from_str::<serde_json::Value>("{invalid")
                .expect_err("invalid JSON"),
        };
        let file_api = Error::FileApi {
            path: PathBuf::from("reply"),
            reason: "no reply index was produced".to_owned(),
        };

        assert!(
            json.to_string()
                .starts_with("failed to parse CMake File API reply `reply/index.json`: ")
        );
        assert_eq!(
            file_api.to_string(),
            "invalid CMake File API response in `reply`: no reply index was produced"
        );
    }

    #[test]
    fn describes_output_problems() {
        let stdout = Error::write_stdout(io::Error::from(io::ErrorKind::BrokenPipe));
        let csv = Error::write_csv(csv::Error::from(io::Error::from(io::ErrorKind::BrokenPipe)));

        assert!(
            stdout
                .to_string()
                .starts_with("failed to write target list to stdout: ")
        );
        assert!(
            csv.to_string()
                .starts_with("failed to encode target list as CSV: ")
        );
        assert!(
            Error::InstallInterruptHandler(ctrlc::Error::MultipleHandlers)
                .to_string()
                .starts_with("failed to install Ctrl+C handler: ")
        );
        assert_eq!(Error::Interrupted.to_string(), "interrupted");
    }
}
