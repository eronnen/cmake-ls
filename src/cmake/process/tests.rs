use std::io::Write as _;

use tempfile::tempdir;

use crate::cancellation::Cancellation;

use super::{BuildTree, OutputStream};

#[test]
fn names_the_actions_of_each_captured_stream() {
    let actions: Vec<_> = [OutputStream::Stdout, OutputStream::Stderr]
        .into_iter()
        .flat_map(|stream| {
            [
                stream.create_action(),
                stream.clone_action(),
                stream.rewind_action(),
                stream.read_action(),
            ]
        })
        .collect();

    for action in &actions {
        assert_eq!(
            actions.iter().filter(|other| *other == action).count(),
            1,
            "`{action}` describes more than one operation"
        );
        assert!(action.contains("stdout") || action.contains("stderr"));
    }
}

#[test]
fn reads_captured_output_from_the_beginning() {
    let build_dir = tempdir().expect("create temporary directory");
    let tree = BuildTree::new(build_dir.path());
    let (mut capture, _target) = tree
        .create_output_capture(OutputStream::Stdout)
        .expect("create the capture");
    let written = "cmake output\n".repeat(20_000);
    capture
        .write_all(written.as_bytes())
        .expect("write captured output");

    let output = tree
        .read_output_capture(&mut capture, OutputStream::Stdout, &Cancellation::default())
        .expect("read the capture");

    assert_eq!(String::from_utf8_lossy(&output), written);
}

#[test]
fn reads_an_empty_capture() {
    let build_dir = tempdir().expect("create temporary directory");
    let tree = BuildTree::new(build_dir.path());
    let (mut capture, _target) = tree
        .create_output_capture(OutputStream::Stderr)
        .expect("create the capture");

    let output = tree
        .read_output_capture(&mut capture, OutputStream::Stderr, &Cancellation::default())
        .expect("read the capture");

    assert!(output.is_empty());
}

#[test]
fn stops_reading_captured_output_when_interrupted() {
    let build_dir = tempdir().expect("create temporary directory");
    let tree = BuildTree::new(build_dir.path());
    let (mut capture, _target) = tree
        .create_output_capture(OutputStream::Stdout)
        .expect("create the capture");
    capture.write_all(b"cmake output\n").expect("write output");
    let cancellation = Cancellation::default();
    cancellation.interrupt();

    let error = tree
        .read_output_capture(&mut capture, OutputStream::Stdout, &cancellation)
        .expect_err("stop reading the capture");

    assert!(error.is_interrupted());
}

#[test]
fn reports_cmake_failures_with_captured_output() {
    let build_dir = tempdir().expect("create temporary directory");

    let error = BuildTree::new(build_dir.path())
        .configure(&Cancellation::default())
        .expect_err("fail without a project file");
    let message = error.to_string();

    assert!(message.starts_with("CMake configuration failed for "));
    assert!(message.contains("CMake stderr:"));
}
