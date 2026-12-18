//! Package verification must reject changes even if the list of regular file names matches.
#![cfg(unix)]

use std::{fs, os::unix::fs::symlink, path::Path, process::Command};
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
        .arg(repo_root().join("scripts/lib/bundled-plugins.sh"))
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
        let dir = root.join(tree).join("com.tasty.image");
        fs::create_dir_all(dir.join("lang")).unwrap();
        fs::write(dir.join("lang/en.toml"), "original").unwrap();
        fs::write(dir.join("resources.json"), "resource").unwrap();
    }
    verify(root, None);
    let dir = root.join("final tree/com.tasty.image");
    let lang = dir.join("lang/en.toml");
    fs::write(&lang, "modified").unwrap();
    verify(root, Some("lang/en.toml"));
    fs::write(&lang, "original").unwrap();
    let resource = dir.join("resources.json");
    fs::remove_file(&resource).unwrap();
    verify(root, Some("resources.json"));
    fs::write(&resource, "resource").unwrap();
    fs::hard_link(&lang, root.join("external")).unwrap();
    verify(root, Some("unexpected plugin entry"));
    fs::remove_file(root.join("external")).unwrap();
    symlink("lang/en.toml", dir.join("extra")).unwrap();
    verify(root, Some("unexpected plugin entry"));
}
