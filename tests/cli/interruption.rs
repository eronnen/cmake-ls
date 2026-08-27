use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

use super::support::{TestProject, wait_for_path};

const FIXTURE_TIMEOUT: Duration = Duration::from_secs(5);

/// A project that blocks while configuring until it is interrupted.
fn sleeping_project(name: &str, marker: &str) -> TestProject {
    let project = TestProject::configured();
    project.replace_cmake_lists(&format!(
        r"
cmake_minimum_required(VERSION 3.14)
project({name} NONE)
execute_process(COMMAND ${{CMAKE_COMMAND}} -E touch
                ${{CMAKE_BINARY_DIR}}/{marker})
execute_process(COMMAND ${{CMAKE_COMMAND}} -E sleep 30)
add_custom_target(waited)
"
    ));

    project
}

/// Start `cmake-ls` and wait until the fixture reports that `CMake` is blocked.
fn start_blocked_cmake_ls(project: &TestProject, marker: &str) -> Child {
    let child = project.spawn_with_piped_output();
    wait_for_path(&project.build_path(marker), FIXTURE_TIMEOUT);

    child
}

fn assert_interrupted(output: &Output, started: Instant) {
    assert_eq!(output.status.code(), Some(130));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    assert!(started.elapsed() < FIXTURE_TIMEOUT);
}

#[test]
fn downstream_pipe_closure_interrupts_active_cmake() {
    let project = sleeping_project("cmake_ls_closed_pipe", "cmake-ls-sleeping");

    let started = Instant::now();
    let mut child = start_blocked_cmake_ls(&project, "cmake-ls-sleeping");
    drop(child.stdout.take().expect("take stdout pipe"));

    let output = child.wait_with_output().expect("wait for cmake-ls");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert!(started.elapsed() < FIXTURE_TIMEOUT);
}

#[test]
fn ctrl_c_interrupts_an_active_cmake_process_group() {
    let project = sleeping_project("cmake_ls_interrupt", "cmake-ls-sleeping");

    let started = Instant::now();
    let child = start_blocked_cmake_ls(&project, "cmake-ls-sleeping");
    send_interrupt(&child);

    let output = child.wait_with_output().expect("wait for cmake-ls");

    assert_interrupted(&output, started);
}

#[test]
fn ctrl_c_cleans_up_descendants_that_keep_output_open() {
    let project = TestProject::configured();
    project.write_source_file(
        "ignore-interrupt.sh",
        r#"trap '' INT
sleep 30 &
trap - INT
touch "$1"
sleep 30
"#,
    );
    project.replace_cmake_lists(
        r"
cmake_minimum_required(VERSION 3.14)
project(cmake_ls_descendant_interrupt NONE)
execute_process(
  COMMAND /bin/sh ${CMAKE_SOURCE_DIR}/ignore-interrupt.sh
          ${CMAKE_BINARY_DIR}/cmake-ls-descendant-sleeping
)
add_custom_target(waited)
",
    );

    let started = Instant::now();
    let child = start_blocked_cmake_ls(&project, "cmake-ls-descendant-sleeping");
    send_interrupt(&child);

    let output = child.wait_with_output().expect("wait for cmake-ls");

    assert_interrupted(&output, started);
}

fn send_interrupt(child: &Child) {
    let signal_status = Command::new("kill")
        .arg("-INT")
        .arg(child.id().to_string())
        .status()
        .expect("send SIGINT");

    assert!(signal_status.success());
}
