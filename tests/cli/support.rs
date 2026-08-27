use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
#[cfg(unix)]
use std::thread;
#[cfg(unix)]
use std::time::{Duration, Instant};

use tempfile::{TempDir, tempdir};

pub const QUERY_DIRECTORY: &str = ".cmake/api/v1/query/client-cmake-ls";

/// The buildable fixture targets with the descriptions `cmake-ls` reports.
pub const EXPECTED_TARGETS: [(&str, &str); 3] = [
    ("app", "executable"),
    ("core", "static library"),
    ("generate", "utility target"),
];

const PROJECT: &str = r"
cmake_minimum_required(VERSION 3.14)
project(cmake_ls_fixture C)

add_executable(app main.c)
add_library(core STATIC core.c)
add_custom_target(generate)
add_library(headers INTERFACE)
";

pub struct TestProject {
    temporary: TempDir,
    source_dir: PathBuf,
    build_dir: PathBuf,
}

impl TestProject {
    pub fn configured() -> Self {
        Self::configured_with_names("source", "build")
    }

    pub fn configured_with_spaces() -> Self {
        Self::configured_with_names("source tree", "build tree")
    }

    pub fn configured_at_default_path(build_name: &str) -> Self {
        Self::configured_with_names("source", build_name)
    }

    pub fn unconfigured() -> Self {
        let temporary = tempdir().expect("create temporary directory");
        let source_dir = temporary.path().join("source");
        let build_dir = temporary.path().join("unconfigured");
        fs::create_dir(&build_dir).expect("create unconfigured directory");

        Self {
            temporary,
            source_dir,
            build_dir,
        }
    }

    fn configured_with_names(source_name: &str, build_name: &str) -> Self {
        let temporary = tempdir().expect("create temporary directory");
        let source_dir = temporary.path().join(source_name);
        let build_dir = temporary.path().join(build_name);
        create_project(&source_dir);
        configure_project(&source_dir, &build_dir);

        Self {
            temporary,
            source_dir,
            build_dir,
        }
    }

    pub fn command(&self) -> Command {
        let mut command = cmake_ls();
        command.arg(&self.build_dir);
        command
    }

    pub fn run(&self) -> Output {
        self.run_with_args(&[])
    }

    pub fn run_with_args(&self, args: &[&str]) -> Output {
        self.command().args(args).output().expect("run cmake-ls")
    }

    /// Start `cmake-ls` with both output streams captured through pipes.
    pub fn spawn_with_piped_output(&self) -> Child {
        self.command()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start cmake-ls")
    }

    pub fn run_from_default_build_directory(&self) -> Output {
        cmake_ls()
            .current_dir(self.temporary.path())
            .output()
            .expect("run cmake-ls")
    }

    pub fn build_path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.build_dir.join(path)
    }

    /// The client query directory inside this project's build tree.
    pub fn query_dir(&self) -> PathBuf {
        self.build_path(QUERY_DIRECTORY)
    }

    pub fn query_path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.query_dir().join(path)
    }

    pub fn replace_cmake_lists(&self, contents: &str) {
        fs::write(self.source_dir.join("CMakeLists.txt"), contents).expect("replace project file");
    }

    pub fn configure_additional_build(&self, build_name: &str) -> PathBuf {
        let build_dir = self.temporary.path().join(build_name);
        configure_project(&self.source_dir, &build_dir);
        build_dir
    }

    #[cfg(unix)]
    pub fn write_source_file(&self, name: &str, contents: &str) {
        fs::write(self.source_dir.join(name), contents).expect("write project fixture");
    }
}

pub fn assert_success(output: &Output) {
    assert_command_success("cmake-ls", output);
}

fn assert_command_success(command: &str, output: &Output) {
    assert!(
        output.status.success(),
        "{command} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Assert that every expected item appears in `items`.
pub fn assert_contains_all(items: &[&str], expected: &[&str], description: &str) {
    for value in expected {
        assert!(
            items.contains(value),
            "{description} does not contain `{value}`: {items:?}"
        );
    }
}

pub fn assert_project_targets(output: &Output) {
    assert_success(output);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let targets: Vec<_> = stdout.lines().collect();

    assert!(
        targets.windows(2).all(|pair| pair[0] < pair[1]),
        "target list is not sorted and unique: {targets:?}"
    );
    let names: Vec<_> = EXPECTED_TARGETS.iter().map(|(name, _)| *name).collect();
    assert_contains_all(&targets, &names, "target list");
    assert!(
        !targets.contains(&"headers"),
        "target list contains non-buildable interface target: {targets:?}"
    );
}

#[cfg(unix)]
pub fn wait_for_path(path: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;

    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for `{}`",
            path.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn cmake_ls() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cmake-ls"))
}

fn create_project(source_dir: &Path) {
    fs::create_dir_all(source_dir).expect("create source directory");
    fs::write(source_dir.join("CMakeLists.txt"), PROJECT).expect("write project file");
    fs::write(source_dir.join("main.c"), "int main(void) { return 0; }\n")
        .expect("write executable source");
    fs::write(source_dir.join("core.c"), "int core(void) { return 0; }\n")
        .expect("write library source");
}

fn configure_project(source_dir: &Path, build_dir: &Path) {
    let output = Command::new("cmake")
        .arg("-S")
        .arg(source_dir)
        .arg("-B")
        .arg(build_dir)
        .output()
        .expect("run CMake");

    assert_command_success("CMake", &output);
}
