use std::fs;

use tempfile::tempdir;

use crate::cancellation::Cancellation;

use super::{BuildTree, QUERY_FILES};

#[test]
fn rejects_a_missing_build_directory() {
    let temporary = tempdir().expect("create temporary directory");
    let build_dir = temporary.path().join("absent");

    let error = BuildTree::new(&build_dir)
        .prepare_query()
        .expect_err("reject a missing build directory");

    assert!(error.is_not_found());
    assert!(error.to_string().contains("inspect build directory"));
}

#[test]
fn rejects_a_build_directory_that_is_a_file() {
    let temporary = tempdir().expect("create temporary directory");
    let build_dir = temporary.path().join("build");
    fs::write(&build_dir, "").expect("write file");

    let error = BuildTree::new(&build_dir)
        .prepare_query()
        .expect_err("reject a file");

    assert!(error.to_string().contains("path is not a directory"));
}

#[test]
fn rejects_an_unconfigured_build_directory() {
    let build_dir = tempdir().expect("create temporary directory");

    let error = BuildTree::new(build_dir.path())
        .prepare_query()
        .expect_err("reject an unconfigured build directory");

    assert!(
        error
            .to_string()
            .contains("CMakeCache.txt is missing; configure the build tree first")
    );
    assert!(!build_dir.path().join(".cmake").exists());
}

#[test]
fn rejects_a_cache_that_is_not_a_regular_file() {
    let build_dir = tempdir().expect("create temporary directory");
    fs::create_dir(build_dir.path().join("CMakeCache.txt")).expect("create cache directory");

    let error = BuildTree::new(build_dir.path())
        .prepare_query()
        .expect_err("reject a directory named like the cache");

    assert!(
        error
            .to_string()
            .contains("CMakeCache.txt is not a regular file")
    );
}

#[test]
fn creates_the_query_files_without_truncating_existing_ones() {
    let build_dir = configured_build_directory();
    let query_dir = build_dir.path().join(".cmake/api/v1/query/client-cmake-ls");
    fs::create_dir_all(&query_dir).expect("create query directory");
    fs::write(query_dir.join(QUERY_FILES[0]), "existing").expect("write existing query");

    let tree = BuildTree::new(build_dir.path());
    tree.prepare_query().expect("prepare the query");
    tree.prepare_query().expect("prepare the query again");

    for query_file in QUERY_FILES {
        assert!(
            query_dir.join(query_file).is_file(),
            "{query_file} is missing"
        );
    }
    assert_eq!(
        fs::read_to_string(query_dir.join(QUERY_FILES[0])).expect("read existing query"),
        "existing"
    );
}

#[test]
fn stops_before_configuring_when_interrupted() {
    let build_dir = configured_build_directory();
    let cancellation = Cancellation::default();
    cancellation.interrupt();

    let error = BuildTree::new(build_dir.path())
        .targets(false, &cancellation)
        .expect_err("stop after preparing the query");

    assert!(error.is_interrupted());
}

fn configured_build_directory() -> tempfile::TempDir {
    let build_dir = tempdir().expect("create temporary directory");
    fs::write(build_dir.path().join("CMakeCache.txt"), "").expect("write cache");
    build_dir
}
