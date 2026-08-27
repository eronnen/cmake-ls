use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::cancellation::Cancellation;

use super::{BuildTree, Version, describe_target_type, resolve_reference, validate_version};

#[test]
fn accepts_codemodel_v2() {
    let result = validate_version(
        Path::new("codemodel.json"),
        "codemodel",
        &Version { major: 2, minor: 9 },
        "codemodel",
        2,
    );

    assert!(result.is_ok());
}

#[test]
fn rejects_other_object_kinds() {
    let result = validate_version(
        Path::new("cache.json"),
        "cache",
        &Version { major: 2, minor: 0 },
        "codemodel",
        2,
    );

    assert!(result.is_err());
}

#[test]
fn rejects_other_codemodel_versions() {
    let result = validate_version(
        Path::new("codemodel.json"),
        "codemodel",
        &Version { major: 3, minor: 0 },
        "codemodel",
        2,
    );

    assert!(result.is_err());
}

#[test]
fn confines_references_to_the_reply_directory() {
    let reply_dir = Path::new("/tmp/reply");

    assert!(resolve_reference(reply_dir, Path::new("codemodel.json")).is_ok());
    assert!(resolve_reference(reply_dir, Path::new("nested/codemodel.json")).is_ok());
    assert!(resolve_reference(reply_dir, Path::new("../codemodel.json")).is_err());
    assert!(resolve_reference(reply_dir, Path::new("/tmp/codemodel.json")).is_err());
    assert!(resolve_reference(reply_dir, Path::new("")).is_err());
}

#[test]
fn reads_sorts_and_deduplicates_targets_across_configurations() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_reply(
        build_dir.path(),
        r#"{
            "kind": "codemodel",
            "version": { "major": 2, "minor": 9 },
            "configurations": [
                {
                    "name": "Debug",
                    "targets": [
                        { "name": "zeta", "jsonFile": "target-zeta.json", "type": "UTILITY" },
                        { "name": "alpha", "jsonFile": "target-alpha.json", "type": "EXECUTABLE" }
                    ]
                },
                {
                    "name": "Release",
                    "targets": [
                        { "name": "alpha", "jsonFile": "target-alpha.json", "type": "EXECUTABLE" },
                        { "name": "middle", "jsonFile": "target-middle.json", "type": "STATIC_LIBRARY" }
                    ]
                }
            ],
            "futureField": true
        }"#,
    );

    let targets = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect("read target names");
    let targets: Vec<_> = targets
        .into_iter()
        .map(|target| (target.name, target.description))
        .collect();

    assert_eq!(
        targets,
        [
            ("alpha".to_owned(), "executable".to_owned()),
            ("middle".to_owned(), "static library".to_owned()),
            ("zeta".to_owned(), "utility target".to_owned())
        ]
    );
}

#[test]
fn describes_unknown_future_target_types() {
    assert_eq!(describe_target_type("FUTURE_TARGET"), "future target");
}

#[test]
fn accepts_an_empty_target_list() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_reply(
        build_dir.path(),
        r#"{
            "kind": "codemodel",
            "version": { "major": 2, "minor": 0 },
            "configurations": [{ "name": "", "targets": [] }]
        }"#,
    );

    let targets = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect("read target names");

    assert!(targets.is_empty());
}

#[test]
fn rejects_a_missing_client_response() {
    let build_dir = tempdir().expect("create temporary build directory");
    let reply_dir = build_dir.path().join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply_dir).expect("create reply directory");
    fs::write(reply_dir.join("index-test.json"), r#"{ "reply": {} }"#).expect("write index");

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("reject missing response");

    assert!(error.to_string().contains("client-cmake-ls"));
}

#[test]
fn reports_malformed_json() {
    let build_dir = tempdir().expect("create temporary build directory");
    let reply_dir = build_dir.path().join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply_dir).expect("create reply directory");
    fs::write(reply_dir.join("index-test.json"), "{invalid").expect("write index");

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("reject malformed JSON");

    assert!(error.to_string().contains("failed to parse"));
}

fn write_reply(build_dir: &Path, codemodel: &str) {
    let reply_dir = build_dir.join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply_dir).expect("create reply directory");
    fs::write(
        reply_dir.join("index-test.json"),
        r#"{
            "reply": {
                "client-cmake-ls": {
                    "codemodel-v2": {
                        "kind": "codemodel",
                        "version": { "major": 2, "minor": 9 },
                        "jsonFile": "codemodel-test.json"
                    }
                }
            }
        }"#,
    )
    .expect("write index");
    fs::write(reply_dir.join("codemodel-test.json"), codemodel).expect("write codemodel");

    let codemodel: serde_json::Value = serde_json::from_str(codemodel).expect("parse codemodel");
    for configuration in codemodel["configurations"]
        .as_array()
        .expect("configuration array")
    {
        for target in configuration["targets"].as_array().expect("target array") {
            let Some(json_file) = target.get("jsonFile").and_then(|value| value.as_str()) else {
                continue;
            };
            let name = target["name"].as_str().expect("target name");
            let target_type = target["type"].as_str().expect("target type");
            fs::write(
                reply_dir.join(json_file),
                serde_json::json!({ "name": name, "type": target_type }).to_string(),
            )
            .expect("write target object");
        }
    }
}

#[test]
fn rejects_a_rejected_query() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_index(
        build_dir.path(),
        "index-test.json",
        r#"{
            "reply": {
                "client-cmake-ls": {
                    "codemodel-v2": { "error": "unknown query file" }
                }
            }
        }"#,
    );

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("reject a rejected query");

    assert!(
        error
            .to_string()
            .contains("CMake rejected the `codemodel-v2` query: unknown query file")
    );
}

#[test]
fn rejects_a_missing_codemodel_response() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_index(
        build_dir.path(),
        "index-test.json",
        r#"{ "reply": { "client-cmake-ls": {} } }"#,
    );

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("reject a missing codemodel response");

    assert!(error.to_string().contains("codemodel-v2"));
}

#[test]
fn requires_a_reply_index() {
    let build_dir = tempdir().expect("create temporary build directory");
    let reply_dir = build_dir.path().join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply_dir).expect("create reply directory");
    fs::write(reply_dir.join("codemodel-test.json"), "{}").expect("write unrelated reply");

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("require a reply index");

    assert!(
        error
            .to_string()
            .contains("CMake 3.14 or newer is required")
    );
}

#[test]
fn reads_the_most_recent_reply_index() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_reply(
        build_dir.path(),
        r#"{
            "kind": "codemodel",
            "version": { "major": 2, "minor": 0 },
            "configurations": [
                {
                    "name": "Debug",
                    "targets": [
                        { "name": "app", "jsonFile": "target-app.json", "type": "EXECUTABLE" }
                    ]
                }
            ]
        }"#,
    );
    let reply_dir = build_dir.path().join(".cmake/api/v1/reply");
    fs::rename(
        reply_dir.join("index-test.json"),
        reply_dir.join("index-2.json"),
    )
    .expect("rename the current index");
    fs::write(reply_dir.join("index-1.json"), "{invalid").expect("write a stale index");

    let targets = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect("read target names");

    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].name, "app");
}

#[test]
fn rejects_inconsistent_target_names() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_reply(
        build_dir.path(),
        r#"{
            "kind": "codemodel",
            "version": { "major": 2, "minor": 0 },
            "configurations": [
                {
                    "name": "Debug",
                    "targets": [
                        { "name": "app", "jsonFile": "target-app.json", "type": "EXECUTABLE" }
                    ]
                }
            ]
        }"#,
    );
    let reply_dir = build_dir.path().join(".cmake/api/v1/reply");
    fs::write(
        reply_dir.join("target-app.json"),
        r#"{ "name": "other", "type": "EXECUTABLE" }"#,
    )
    .expect("rewrite the target object");

    let error = BuildTree::new(build_dir.path())
        .read_targets(&Cancellation::default())
        .expect_err("reject inconsistent target names");

    assert!(
        error
            .to_string()
            .contains("target reference names `app`, but target object names `other`")
    );
}

#[test]
fn stops_reading_a_reply_when_interrupted() {
    let build_dir = tempdir().expect("create temporary build directory");
    write_index(
        build_dir.path(),
        "index-test.json",
        r#"{ "reply": { "client-cmake-ls": {} } }"#,
    );
    let cancellation = Cancellation::default();
    cancellation.interrupt();

    let error = BuildTree::new(build_dir.path())
        .read_targets(&cancellation)
        .expect_err("stop reading the reply");

    assert!(error.is_interrupted());
}

#[test]
fn reuses_a_reply_that_is_newer_than_every_cmake_input() {
    let project = FreshReply::new();

    let targets = BuildTree::new(project.build_dir())
        .read_fresh_targets(&Cancellation::default())
        .expect("read fresh target names")
        .expect("reply is current");

    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].name, "app");
}

#[test]
fn ignores_a_reply_older_than_a_cmake_input() {
    let project = FreshReply::new();
    let input = fs::File::options()
        .write(true)
        .open(project.source_dir().join("CMakeLists.txt"))
        .expect("open the project file");
    input
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .expect("age the reply relative to the project file");

    let targets = BuildTree::new(project.build_dir())
        .read_fresh_targets(&Cancellation::default())
        .expect("read fresh target names");

    assert!(targets.is_none());
}

#[test]
fn ignores_a_reply_for_a_project_that_verifies_globs() {
    let project = FreshReply::new();
    let verifier = project.build_dir().join("CMakeFiles");
    fs::create_dir_all(&verifier).expect("create CMakeFiles directory");
    fs::write(verifier.join("VerifyGlobs.cmake"), "").expect("write glob verifier");

    let targets = BuildTree::new(project.build_dir())
        .read_fresh_targets(&Cancellation::default())
        .expect("read fresh target names");

    assert!(targets.is_none());
}

#[test]
fn ignores_a_reply_without_a_cmake_files_response() {
    let project = FreshReply::new();
    fs::write(
        project.index_path(),
        r#"{
            "reply": {
                "client-cmake-ls": {
                    "codemodel-v2": {
                        "kind": "codemodel",
                        "version": { "major": 2, "minor": 0 },
                        "jsonFile": "codemodel-test.json"
                    }
                }
            }
        }"#,
    )
    .expect("rewrite the index");

    let targets = BuildTree::new(project.build_dir())
        .read_fresh_targets(&Cancellation::default())
        .expect("read fresh target names");

    assert!(targets.is_none());
}

#[test]
fn ignores_a_reply_without_a_client_response() {
    let project = FreshReply::new();
    fs::write(project.index_path(), r#"{ "reply": {} }"#).expect("rewrite the index");

    let targets = BuildTree::new(project.build_dir())
        .read_fresh_targets(&Cancellation::default())
        .expect("read fresh target names");

    assert!(targets.is_none());
}

/// A build tree whose File API reply is newer than the project sources.
struct FreshReply {
    _temporary: tempfile::TempDir,
    source_dir: PathBuf,
    build_dir: PathBuf,
}

impl FreshReply {
    fn new() -> Self {
        let temporary = tempdir().expect("create temporary directory");
        let source_dir = temporary.path().join("source");
        let build_dir = temporary.path().join("build");
        fs::create_dir_all(&source_dir).expect("create source directory");
        fs::write(source_dir.join("CMakeLists.txt"), "project(fixture)\n")
            .expect("write project file");

        write_reply(
            &build_dir,
            r#"{
                "kind": "codemodel",
                "version": { "major": 2, "minor": 0 },
                "configurations": [
                    {
                        "name": "Debug",
                        "targets": [
                            { "name": "app", "jsonFile": "target-app.json", "type": "EXECUTABLE" }
                        ]
                    }
                ]
            }"#,
        );
        let reply_dir = build_dir.join(".cmake/api/v1/reply");
        fs::write(
            reply_dir.join("cmake-files-test.json"),
            serde_json::json!({
                "kind": "cmakeFiles",
                "version": { "major": 1, "minor": 0 },
                "paths": { "source": source_dir },
                "inputs": [{ "path": "CMakeLists.txt" }]
            })
            .to_string(),
        )
        .expect("write cmakeFiles reply");
        fs::write(
            reply_dir.join("index-test.json"),
            r#"{
                "reply": {
                    "client-cmake-ls": {
                        "codemodel-v2": {
                            "kind": "codemodel",
                            "version": { "major": 2, "minor": 0 },
                            "jsonFile": "codemodel-test.json"
                        },
                        "cmakeFiles-v1": {
                            "kind": "cmakeFiles",
                            "version": { "major": 1, "minor": 0 },
                            "jsonFile": "cmake-files-test.json"
                        }
                    }
                }
            }"#,
        )
        .expect("write index");

        Self {
            _temporary: temporary,
            source_dir,
            build_dir,
        }
    }

    fn source_dir(&self) -> &Path {
        &self.source_dir
    }

    fn build_dir(&self) -> &Path {
        &self.build_dir
    }

    fn index_path(&self) -> PathBuf {
        self.build_dir.join(".cmake/api/v1/reply/index-test.json")
    }
}

fn write_index(build_dir: &Path, name: &str, contents: &str) {
    let reply_dir = build_dir.join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply_dir).expect("create reply directory");
    fs::write(reply_dir.join(name), contents).expect("write index");
}
