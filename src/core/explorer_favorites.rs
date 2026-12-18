//! surface와 무관한 즐겨찾기 목록을 explorer-favorites.toml에 저장한다.
//! add·remove는 메모리만 바꾸며 저장은 SharedList가 불변 snapshot으로 접수한다. layout snapshot에는 포함하지 않는다.
//! 프로세스의 원본은 [`crate::core::shared_list::SharedList`] 하나이고, engine은 그리기용 사본만 가진다.

use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplorerFavorite {
    /// add에서 빈 라벨은 파일명 또는 전체 경로로 대체한다.
    pub label: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExplorerFavorites {
    #[serde(default, rename = "favorite")]
    pub items: Vec<ExplorerFavorite>,
}

impl ExplorerFavorites {
    pub fn config_path() -> Option<PathBuf> {
        tasty_utils::path::tasty_home().map(|dir| dir.join_local("explorer-favorites.toml"))
    }

    /// 같은 경로가 있으면 라벨을 바꾼다. 비어 있는 라벨은 경로에서 만들며 저장은 호출자가 맡는다.
    pub fn add(&mut self, path: PathBuf, label: String) {
        let label = if label.trim().is_empty() {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned())
        } else {
            label.trim().to_string()
        };
        if let Some(existing) = self.items.iter_mut().find(|f| f.path == path) {
            existing.label = label;
        } else {
            self.items.push(ExplorerFavorite { label, path });
        }
    }

    /// 해당 경로를 목록에서 지운다. 저장은 호출자가 맡는다.
    pub fn remove(&mut self, path: &Path) {
        self.items.retain(|f| f.path != path);
    }
}

impl crate::core::shared_list::PersistedList for ExplorerFavorites {
    const NAME: &'static str = "explorer favorites";
    fn config_path() -> Option<PathBuf> {
        Self::config_path()
    }
}

/// 원격 파일을 클라이언트의 경로로 해석하지 않는다. 서버에서만 OS 경로로 변환한다.
pub(crate) fn remote(
    list: &crate::core::shared_list::SharedList<ExplorerFavorites>,
    holder: bool,
    change: tasty_ipc::favorites::Change,
) -> Result<Vec<tasty_ipc::favorites::Favorite>, String> {
    use tasty_ipc::favorites::{Change, Favorite};
    if !holder {
        return Err("not_holder".into());
    }
    let valid =
        |path: &str| path.len() <= 32768 && !path.contains('\0') && Path::new(path).is_absolute();
    match change {
        Change::List => {}
        Change::Add(Favorite { path, label })
            if valid(&path) && label.len() <= 1024 && !label.contains(['\0', '\r', '\n']) =>
        {
            list.update(|items| items.add(path.into(), label))
        }
        Change::Remove { path } if valid(&path) => {
            list.update(|items| items.remove(Path::new(&path)))
        }
        _ => return Err("invalid_favorite".into()),
    }
    list.read(|items| {
        let mut remaining = 512_usize * 1024;
        items
            .items
            .iter()
            .map(|item| {
                let path = item.path.to_str().ok_or("invalid_path")?;
                remaining = remaining
                    .checked_sub(path.len() + item.label.len() + 32)
                    .ok_or("favorites_too_large")?;
                Ok(Favorite {
                    path: path.to_owned(),
                    label: item.label.clone(),
                })
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_holder_may_edit_the_server_replica() {
        use tasty_ipc::favorites::{Change, Favorite};
        let list = crate::core::shared_list::SharedList::<ExplorerFavorites>::default();
        let path = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let add = Change::Add(Favorite {
            path: path.clone(),
            label: "remote".into(),
        });
        assert!(remote(&list, false, add.clone()).is_err());
        assert!(remote(&list, true, Change::List).unwrap().is_empty());
        assert_eq!(remote(&list, true, add).unwrap()[0].path, path);
        assert!(
            remote(
                &list,
                true,
                Change::Remove {
                    path: "relative".into()
                }
            )
            .is_err()
        );
        assert!(
            remote(&list, true, Change::Remove { path })
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn add_dedups_by_path_and_updates_label() {
        let mut favs = ExplorerFavorites::default();
        favs.items.push(ExplorerFavorite {
            label: "old".into(),
            path: PathBuf::from("/tmp/a"),
        });
        favs.add(PathBuf::from("/tmp/a"), "new".into());
        assert_eq!(favs.items.len(), 1);
        assert_eq!(favs.items[0].label, "new");
    }

    #[test]
    fn add_empty_label_falls_back_to_filename() {
        let mut favs = ExplorerFavorites::default();
        favs.add(PathBuf::from("/tmp/Downloads"), "  ".into());
        assert_eq!(favs.items[0].label, "Downloads");
    }

    #[test]
    fn remove_by_path() {
        let mut favs = ExplorerFavorites::default();
        favs.items.push(ExplorerFavorite {
            label: "a".into(),
            path: PathBuf::from("/tmp/a"),
        });
        favs.remove(Path::new("/tmp/a"));
        assert!(favs.items.is_empty());
    }
}
