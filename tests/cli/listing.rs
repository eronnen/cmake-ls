use std::process::Output;

use super::support::{
    EXPECTED_TARGETS, QUERY_DIRECTORY, TestProject, assert_contains_all, assert_project_targets,
    assert_success,
};

#[test]
fn lists_buildable_targets_from_the_default_build_directory() {
    let project = TestProject::configured();
    let debug_build = project.configure_additional_build("build/debug");
    let release_build = project.configure_additional_build("build/release");

    let output = project.run_from_default_build_directory();

    assert_project_targets(&output);
    assert!(output.stderr.is_empty());
    assert!(project.query_path("codemodel-v2").is_file());
    assert!(project.query_path("cmakeFiles-v1").is_file());
    assert!(!debug_build.join(QUERY_DIRECTORY).exists());
    assert!(!release_build.join(QUERY_DIRECTORY).exists());
}

#[test]
fn falls_back_to_the_debug_build_directory_before_release() {
    let project = TestProject::configured_at_default_path("build/debug");
    let release_build = project.configure_additional_build("build/release");

    let output = project.run_from_default_build_directory();

    assert_project_targets(&output);
    assert!(project.query_dir().is_dir());
    assert!(!release_build.join(QUERY_DIRECTORY).exists());
}

#[test]
fn falls_back_to_the_release_build_directory() {
    let project = TestProject::configured_at_default_path("build/release");

    let output = project.run_from_default_build_directory();

    assert_project_targets(&output);
    assert!(project.query_dir().is_dir());
}

#[test]
fn accepts_an_explicit_build_directory_with_spaces() {
    let project = TestProject::configured_with_spaces();

    let output = project.run();

    assert_project_targets(&output);
}

#[test]
fn long_plain_listing_includes_target_descriptions() {
    let project = TestProject::configured();

    let output = project.run_with_args(&["--long"]);

    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    let targets: Vec<_> = stdout.lines().collect();
    let expected: Vec<_> = EXPECTED_TARGETS
        .iter()
        .map(|(name, description)| format!("{name}\t{description}"))
        .collect();
    let expected: Vec<_> = expected.iter().map(String::as_str).collect();
    assert_contains_all(&targets, &expected, "long target list");
    assert!(output.stderr.is_empty());
}

#[test]
fn long_table_listing_includes_target_descriptions() {
    let project = TestProject::configured();

    let output = project.run_with_args(&["--long", "--format", "table"]);

    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(stdout.contains('╭'));
    assert!(stdout.contains("Target"));
    assert!(stdout.contains("Description"));
    for (name, description) in EXPECTED_TARGETS {
        assert!(
            stdout
                .lines()
                .any(|line| line.contains(name) && line.contains(description)),
            "long target table does not contain `{name}` with description `{description}`:\n{stdout}"
        );
    }
    assert!(output.stderr.is_empty());
}

#[test]
fn long_csv_output_is_nushell_compatible() {
    let project = TestProject::configured();

    let short_output = project.run_with_args(&["--format", "csv"]);

    assert_success(&short_output);
    let short_records = csv_records(&short_output, &["name"]);
    assert!(short_records.iter().all(|record| record.len() == 1));

    let output = project.run_with_args(&["--long", "--format", "csv"]);

    assert_success(&output);
    let targets = csv_records(&output, &["name", "description"]);
    for (name, description) in EXPECTED_TARGETS {
        let expected = vec![name.to_owned(), description.to_owned()];
        assert!(
            targets.contains(&expected),
            "CSV target list does not contain `{expected:?}`: {targets:?}"
        );
    }
    assert!(output.stderr.is_empty());
}

/// Parse CSV output, asserting that it starts with the expected header record.
fn csv_records(output: &Output, headers: &[&str]) -> Vec<Vec<String>> {
    let mut reader = csv::Reader::from_reader(output.stdout.as_slice());
    assert!(
        reader
            .headers()
            .expect("CSV headers")
            .iter()
            .eq(headers.iter().copied())
    );

    reader
        .records()
        .map(|record| {
            record
                .expect("CSV record")
                .iter()
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

#[test]
fn treats_a_closed_stdout_pipe_as_normal_termination() {
    let project = TestProject::configured();
    let mut child = project.spawn_with_piped_output();
    drop(child.stdout.take().expect("take stdout pipe"));

    let output = child.wait_with_output().expect("wait for cmake-ls");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

#[test]
fn reuses_a_current_file_api_reply_without_running_cmake() {
    let project = TestProject::configured();
    let initial_output = project.run();
    assert_project_targets(&initial_output);

    let output = project
        .command()
        .env("PATH", "")
        .output()
        .expect("run cmake-ls without CMake on PATH");

    assert_success(&output);
    assert_eq!(output.stdout, initial_output.stdout);
    assert!(output.stderr.is_empty());
}

#[test]
fn refresh_regenerates_even_when_the_file_api_reply_is_current() {
    let project = TestProject::configured();
    assert_success(&project.run());

    let output = project
        .command()
        .arg("--refresh")
        .env("PATH", "")
        .output()
        .expect("run cmake-ls without CMake on PATH");

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("failed to run `cmake`"));
}
