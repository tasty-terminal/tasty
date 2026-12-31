//! File inventory for comparing a plugin folder with its installed copy.
//! The inventory describes bytes, not a publisher or an authorization decision.

use tasty_utils::local_path::LocalPathExt as _;

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageFiles(Vec<Entry>);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    bytes: u64,
    digest: [u8; 32],
}

fn ordinary(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other(
                "plugin folders cannot contain reparse points",
            ));
        }
    }
    if !(metadata.is_file() || metadata.is_dir()) {
        return Err(io::Error::other(
            "plugin folders require regular files and directories",
        ));
    }
    Ok(metadata)
}

#[cfg(windows)]
fn single_link(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: the borrow keeps the handle live and the output is sized for this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetFileInformationByHandle succeeded and initialized the output.
    Ok(unsafe { info.assume_init() }.nNumberOfLinks == 1)
}

#[cfg(unix)]
fn single_link(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink() == 1)
}

fn fingerprint(path: &Path, name: String) -> io::Result<Entry> {
    let mut file = File::open(path)?;
    if !single_link(&file)? {
        return Err(io::Error::other("plugin files must not have hard links"));
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 16384];
    let mut bytes = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        bytes += n as u64;
    }
    Ok(Entry {
        name,
        bytes,
        digest: hash.finalize().into(),
    })
}

impl PackageFiles {
    /// Collect slash-separated relative file names in byte order.
    /// Reject sibling names that differ only by case, including empty directories.
    /// Never silently skip an unreadable entry.
    pub fn capture(root: &Path) -> io::Result<Self> {
        if !ordinary(root)?.is_dir() {
            return Err(io::Error::other("expected a plugin directory"));
        }
        let mut pending = vec![(PathBuf::from(root), String::new())];
        let mut files = Vec::new();
        while let Some((dir, prefix)) = pending.pop() {
            let mut siblings = Vec::new();
            for item in fs::read_dir(&dir)? {
                let leaf = item?
                    .file_name()
                    .into_string()
                    .map_err(|_| io::Error::other("non-UTF-8 plugin path"))?;
                if leaf.contains('\\') {
                    return Err(io::Error::other("ambiguous plugin path separator"));
                }
                siblings.push((leaf.to_lowercase(), leaf));
            }
            siblings.sort_unstable();
            for [(left, a), (right, b)] in siblings.array_windows() {
                if left == right {
                    return Err(io::Error::other(format!(
                        "plugin paths differ only by case: {prefix}{a} and {prefix}{b}"
                    )));
                }
            }
            for (_, leaf) in siblings {
                let name = format!("{prefix}{leaf}");
                let path = dir.join_local(leaf);
                if ordinary(&path)?.is_dir() {
                    pending.push((path, format!("{name}/")));
                } else {
                    files.push(fingerprint(&path, name)?);
                }
            }
        }
        files.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(Self(files))
    }
}

pub fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dest_path = dst.join_local(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dest_path)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &dest_path)?;
        } else {
            return Err(std::io::Error::other("expected a regular plugin file"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_names_and_membership_are_compared_even_for_unchanged_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join_local("tasty-plugin.toml"), "manifest").unwrap();
        fs::create_dir(root.join_local("lang")).unwrap();
        fs::write(root.join_local("lang/en.toml"), "one").unwrap();
        let original = PackageFiles::capture(root).unwrap();
        assert_eq!(original.0[0].name, "lang/en.toml");
        fs::create_dir(root.join_local("empty")).unwrap();
        assert_eq!(original, PackageFiles::capture(root).unwrap());
        fs::write(root.join_local("lang/en.toml"), "two").unwrap();
        assert_ne!(original, PackageFiles::capture(root).unwrap());
        fs::remove_file(root.join_local("lang/en.toml")).unwrap();
        assert_ne!(original, PackageFiles::capture(root).unwrap());
        fs::write(root.join_local("lang/other.toml"), "one").unwrap();
        assert_ne!(original, PackageFiles::capture(root).unwrap());
        fs::write(root.join_local("lang/en.toml"), "one").unwrap();
        assert_ne!(original, PackageFiles::capture(root).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_file_names_that_differ_only_by_case() {
        let tmp = tempfile::tempdir().unwrap();
        let lang = tmp.path().join_local("lang");
        fs::create_dir(&lang).unwrap();
        fs::write(lang.join_local("en.toml"), "one").unwrap();
        fs::write(lang.join_local("EN.toml"), "two").unwrap();

        let error = PackageFiles::capture(tmp.path()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "plugin paths differ only by case: lang/EN.toml and lang/en.toml"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_directory_names_that_differ_only_by_case_even_with_distinct_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join_local("Lang")).unwrap();
        fs::create_dir(root.join_local("lang")).unwrap();
        fs::write(root.join_local("Lang/a"), "one").unwrap();
        fs::write(root.join_local("lang/b"), "two").unwrap();

        let error = PackageFiles::capture(root).unwrap_err();
        assert_eq!(
            error.to_string(),
            "plugin paths differ only by case: Lang and lang"
        );
    }

    #[test]
    fn allows_similar_names_in_distinct_directories() {
        let tmp = tempfile::tempdir().unwrap();
        for (dir, file) in [("a", "x.txt"), ("A2", "x.txt"), ("b", "X.txt")] {
            let dir = tmp.path().join_local(dir);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join_local(file), "text").unwrap();
        }
        assert_eq!(PackageFiles::capture(tmp.path()).unwrap().0.len(), 3);
    }

    #[test]
    fn hard_links_are_not_inventory_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join_local("file");
        fs::write(&file, "text").unwrap();
        fs::hard_link(file, tmp.path().join_local("other")).unwrap();
        assert!(PackageFiles::capture(tmp.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn linked_directories_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(tmp.path(), tmp.path().join_local("back")).unwrap();
        assert!(PackageFiles::capture(tmp.path()).is_err());
    }
}
