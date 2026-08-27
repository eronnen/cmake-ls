//! List buildable targets from an existing `CMake` build tree.

mod cancellation;
mod cmake;
mod error;

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser as _, ValueEnum};
use tabled::{builder::Builder, settings::Style};

use crate::cancellation::Cancellation;
use crate::cmake::{CACHE_FILE, Target};
use crate::error::Error;

const DEFAULT_BUILD_DIRECTORIES: [&str; 3] = ["build", "build/debug", "build/release"];
const TABLE_HEADERS: [&str; 2] = ["Target", "Description"];
const CSV_HEADERS: [&str; 2] = ["name", "description"];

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

    let columns = if cli.descriptions { 2 } else { 1 };

    match cli.format.unwrap_or_default() {
        OutputFormat::Plain => {
            for target in &targets {
                cancellation.checkpoint()?;
                write_tab_separated(&mut output, &fields(target)[..columns])
                    .map_err(Error::write_stdout)?;
            }
        }
        OutputFormat::Table => {
            let mut builder = Builder::default();
            builder.push_record(TABLE_HEADERS[..columns].iter().copied());
            for target in &targets {
                cancellation.checkpoint()?;
                builder.push_record(fields(target)[..columns].iter().copied());
            }
            let mut table = builder.build();
            table.with(Style::rounded());
            cancellation.checkpoint()?;
            writeln!(output, "{table}").map_err(Error::write_stdout)?;
        }
        OutputFormat::Csv => {
            let mut writer = csv::Writer::from_writer(&mut output);
            writer
                .write_record(&CSV_HEADERS[..columns])
                .map_err(Error::write_csv)?;
            for target in &targets {
                cancellation.checkpoint()?;
                writer
                    .write_record(&fields(target)[..columns])
                    .map_err(Error::write_csv)?;
            }
            writer.flush().map_err(Error::write_stdout)?;
        }
    }

    output.flush().map_err(Error::write_stdout)
}

/// The output fields of a target, ordered as the listing columns.
fn fields(target: &Target) -> [&str; 2] {
    [&target.name, &target.description]
}

fn write_tab_separated(output: &mut impl Write, fields: &[&str]) -> io::Result<()> {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            output.write_all(b"\t")?;
        }
        output.write_all(field.as_bytes())?;
    }

    output.write_all(b"\n")
}

fn find_default_build_directory() -> PathBuf {
    DEFAULT_BUILD_DIRECTORIES
        .iter()
        .map(PathBuf::from)
        .find(|path| path.join(CACHE_FILE).is_file())
        .unwrap_or_else(|| Path::new(DEFAULT_BUILD_DIRECTORIES[0]).to_path_buf())
}
