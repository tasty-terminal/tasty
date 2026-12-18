//! Package verification must reject changes even if the list of regular file names matches.
#![cfg(unix)]

use std::{fs, os::unix::fs::symlink, path::Path, process::Command};
use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::{repo_root, temp_scratch::Scratch};

fn verify(cwd: &Path, expected: Option<&str>) {
    let output = Command::new("bash")
        .current_dir(cwd)
        .args([
            "-eu",
            "-o",
            "pipefail",
            "-c",
            r#"source "$1"; verify_bundled_plugin_tree "final tree" fixture"#,
            "verify",
        ])
        .arg(repo_root().join_local("scripts/lib/bundled-plugins.sh"))
        .output()
        .expect("run the package verifier");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.success(), expected.is_none(), "{stderr}");
    if let Some(reason) = expected {
        assert!(stderr.contains(reason), "{stderr}");
    }
}

#[test]
fn extracted_packages_preserve_resources_contents_and_file_types() {
    let tmp = Scratch::new("packaged-plugin-tree");
    let root = tmp.path();
    for tree in ["target/bundled-plugins", "final tree"] {
        let dir = root.join_local(tree).join_local("com.tasty.image");
        fs::create_dir_all(dir.join_local("lang")).unwrap();
        fs::write(dir.join_local("lang/en.toml"), "original").unwrap();
        fs::write(dir.join_local("resources.json"), "resource").unwrap();
    }
    verify(root, None);
    let dir = root.join_local("final tree/com.tasty.image");
    let lang = dir.join_local("lang/en.toml");
    fs::write(&lang, "modified").unwrap();
    verify(root, Some("lang/en.toml"));
    fs::write(&lang, "original").unwrap();
    let resource = dir.join_local("resources.json");
    fs::remove_file(&resource).unwrap();
    verify(root, Some("resources.json"));
    fs::write(&resource, "resource").unwrap();
    fs::hard_link(&lang, root.join_local("external")).unwrap();
    verify(root, Some("unexpected plugin entry"));
    fs::remove_file(root.join_local("external")).unwrap();
    symlink("lang/en.toml", dir.join_local("extra")).unwrap();
    verify(root, Some("unexpected plugin entry"));
}
