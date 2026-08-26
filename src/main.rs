//! List buildable targets from an existing `CMake` build tree.

mod cancellation;
mod cmake;
mod error;

use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser as _, ValueEnum};
use tabled::{builder::Builder, settings::Style};

use crate::cancellation::Cancellation;
use crate::error::Error;

const DEFAULT_BUILD_DIRECTORIES: [&str; 3] = ["build", "build/debug", "build/release"];

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum OutputFormat {
    #[default]
    Plain,
    Table,
    Csv,
}

#[derive(Debug, clap::Parser)]
#[command(
    version,
    about = "List buildable targets from an existing CMake build tree"
)]
struct Cli {
    /// Regenerate the File API reply even when the existing reply is current.
    #[arg(long, help = "Regenerate the File API reply before listing targets")]
    pub refresh: bool,

    /// Include a human-readable target type after each target name.
    #[arg(
        short = 'l',
        long = "long",
        help = "Include a description of each target"
    )]
    pub descriptions: bool,

    /// Select the target-list output format.
    #[arg(long, value_enum, value_name = "FORMAT")]
    pub format: Option<OutputFormat>,

    /// Existing `CMake` build directory. If omitted, searches common locations.
    #[arg(
        value_name = "BUILD_DIR",
        help = "Existing CMake build directory [default: first configured of build, build/debug, build/release]"
    )]
    pub build_dir: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let cancellation = match Cancellation::install() {
        Ok(cancellation) => cancellation,
        Err(error) => {
            eprintln!("cmake-ls: {error}");
            return ExitCode::FAILURE;
        }
    };

    match run(&cli, &cancellation) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.is_interrupted() => ExitCode::from(130),
        Err(error) if error.is_broken_pipe() => {
            if cancellation.interrupt_count() > 0 {
                ExitCode::from(130)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            eprintln!("cmake-ls: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli, cancellation: &Cancellation) -> Result<(), Error> {
    let build_dir = cli
        .build_dir
        .clone()
        .unwrap_or_else(find_default_build_directory);
    let build_tree = cmake::BuildTree::new(&build_dir);
    let targets = build_tree.targets(cli.refresh, cancellation)?;
    cancellation.checkpoint()?;
    let stdout = io::stdout();
    let mut output = BufWriter::new(stdout.lock());

    match cli.format.unwrap_or_default() {
        OutputFormat::Plain => {
            for target in targets {
                cancellation.checkpoint()?;
                if cli.descriptions {
                    writeln!(output, "{}\t{}", target.name, target.description)
                        .map_err(Error::write_stdout)?;
                } else {
                    writeln!(output, "{}", target.name).map_err(Error::write_stdout)?;
                }
            }
        }
        OutputFormat::Table => {
            let mut builder = Builder::default();
            if cli.descriptions {
                builder.push_record(["Target", "Description"]);
                for target in &targets {
                    cancellation.checkpoint()?;
                    builder.push_record([target.name.as_str(), target.description.as_str()]);
                }
            } else {
                builder.push_record(["Target"]);
                for target in &targets {
                    cancellation.checkpoint()?;
                    builder.push_record([target.name.as_str()]);
                }
            }
            let mut table = builder.build();
            table.with(Style::rounded());
            cancellation.checkpoint()?;
            writeln!(output, "{table}").map_err(Error::write_stdout)?;
        }
        OutputFormat::Csv => {
            let mut writer = csv::Writer::from_writer(&mut output);
            if cli.descriptions {
                writer
                    .write_record(["name", "description"])
                    .map_err(Error::write_csv)?;
                for target in targets {
                    cancellation.checkpoint()?;
                    writer
                        .write_record([target.name, target.description])
                        .map_err(Error::write_csv)?;
                }
            } else {
                writer.write_record(["name"]).map_err(Error::write_csv)?;
                for target in targets {
                    cancellation.checkpoint()?;
                    writer
                        .write_record([target.name])
                        .map_err(Error::write_csv)?;
                }
            }
            writer.flush().map_err(Error::write_stdout)?;
        }
    }

    output.flush().map_err(Error::write_stdout)
}

fn find_default_build_directory() -> PathBuf {
    DEFAULT_BUILD_DIRECTORIES
        .iter()
        .map(PathBuf::from)
        .find(|path| path.join("CMakeCache.txt").is_file())
        .unwrap_or_else(|| Path::new(DEFAULT_BUILD_DIRECTORIES[0]).to_path_buf())
}
