//! Stable tutorial content identifiers; display order is independent of saved progress.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerTarget {
    WorkspaceList,
    Tools,
    Plugins,
    Settings,
    ContentArea,
    TabHeader,
    Pane,
    Surface,
    Summary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Read,
    Prepare,
    SplitSurface,
    NewTab,
    SwitchTab,
    SplitPane,
    OpenPalette,
}

pub struct Step {
    pub id: &'static str,
    pub target: MarkerTarget,
    pub title_key: &'static str,
    pub body_key: &'static str,
    pub requirement: Requirement,
    pub action: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Track {
    #[default]
    Basic,
    Advanced,
    InDepth,
    Custom,
}

pub const TRACKS: [Track; 4] = [Track::Basic, Track::Advanced, Track::InDepth, Track::Custom];

pub struct Topic {
    pub track: Track,
    pub id: &'static str,
    pub revision: u32,
    pub title_key: &'static str,
    pub desc_key: &'static str,
    pub steps: &'static [Step],
}

impl Step {
    /// 단계의 단축키가 미지정일 때 단축키 자리에 보이는 문구 키. 분할 단계는 단축키 밖의 경로인 명령 팔레트를
    /// 가리키고, 다른 단계는 메뉴를 가리킨다.
    pub fn binding_unset_key(&self) -> &'static str {
        match self.id {
            "split_pane" => "tutorial.binding_unset_palette",
            _ => "tutorial.binding_unset",
        }
    }
}

macro_rules! step {
    ($id:literal, $target:ident, $req:ident, $action:expr) => {
        Step {
            id: $id,
            target: MarkerTarget::$target,
            title_key: concat!("tutorial.step_", $id, "_title"),
            body_key: concat!("tutorial.step_", $id, "_body"),
            requirement: Requirement::$req,
            action: $action,
        }
    };
}

pub fn all_topics() -> &'static [Topic] {
    &TOPICS
}

pub const BASICS_STEPS: &[Step] = &[
    step!("sidebar_list", WorkspaceList, Read, None),
    step!("sidebar_groups", WorkspaceList, Read, None),
    step!("sidebar_tools", Tools, Read, None),
    step!("sidebar_plugins", Plugins, Read, None),
    step!("sidebar_settings", Settings, Read, None),
];

macro_rules! guide {
    ($id:literal, $title:literal, $description:literal, $track:ident, $steps:expr) => {
        Topic {
            id: $id,
            track: Track::$track,
            revision: 1,
            title_key: $title,
            desc_key: $description,
            steps: $steps,
        }
    };
}

static TOPICS: [Topic; 11] = [
    Topic {
        id: "basics",
        track: Track::Basic,
        revision: 2,
        title_key: "tutorial.topic_basics_title",
        desc_key: "tutorial.topic_basics_desc",
        steps: BASICS_STEPS,
    },
    guide!(
        "layout",
        "tutorial.topic_layout_title",
        "tutorial.topic_layout_desc",
        Basic,
        &[
            step!("example_intro", Summary, Prepare, None),
            step!("pane", Pane, Read, None),
            step!("tab", TabHeader, Read, None),
            step!("surface", Surface, Read, None),
        ]
    ),
    Topic {
        track: Track::Basic,
        id: "layout-practice",
        revision: 1,
        title_key: "tutorial.topic_practice_title",
        desc_key: "tutorial.topic_practice_desc",
        steps: &[
            step!("prepare", Summary, Prepare, None),
            step!(
                "split_surface",
                Surface,
                SplitSurface,
                Some("split_surface_vertical")
            ),
            step!("new_tab", TabHeader, NewTab, Some("new_tab")),
            step!("switch_tab", TabHeader, SwitchTab, None),
            step!("split_pane", Pane, SplitPane, Some("split_pane_vertical")),
            step!("practice_done", Summary, Read, None),
        ],
    },
    guide!(
        "workflow",
        "tutorial.topic_workflow_title",
        "tutorial.topic_workflow_desc",
        Advanced,
        &[
            step!("arrange", ContentArea, Read, None),
            step!("reuse", Summary, Read, None)
        ]
    ),
    guide!(
        "explore",
        "tutorial.topic_explore_title",
        "tutorial.topic_explore_desc",
        Advanced,
        &[
            step!("browse", Summary, Read, Some("open_explorer")),
            step!("preview", Summary, Read, None)
        ]
    ),
    guide!(
        "handler",
        "tutorial.topic_handler_title",
        "tutorial.topic_handler_desc",
        Advanced,
        &[
            step!("associate", Settings, Read, None),
            step!("open_file", Summary, Read, None)
        ]
    ),
    guide!(
        "capture",
        "tutorial.topic_capture_title",
        "tutorial.topic_capture_desc",
        Advanced,
        &[
            step!(
                "capture_area",
                Summary,
                Read,
                Some("screenshot_to_clipboard")
            ),
            step!("paste_capture", Summary, Read, None)
        ]
    ),
    guide!(
        "pipeline",
        "tutorial.topic_pipeline_title",
        "tutorial.topic_pipeline_desc",
        InDepth,
        &[
            step!("define_tasks", Summary, Read, None),
            step!("inspect_workflow", Tools, Read, None)
        ]
    ),
    guide!(
        "remote",
        "tutorial.topic_remote_title",
        "tutorial.topic_remote_desc",
        InDepth,
        &[
            step!("ssh_profile", Tools, Read, None),
            step!("attach_profile", Summary, Read, None),
            step!("remote_badge", Summary, Read, None)
        ]
    ),
    guide!(
        "extensions",
        "tutorial.topic_extensions_title",
        "tutorial.topic_extensions_desc",
        InDepth,
        &[
            step!("plugin_manager", Plugins, Read, None),
            step!("plugin_tools", Tools, Read, None)
        ]
    ),
    guide!(
        "scripts",
        "tutorial.topic_scripts_title",
        "tutorial.topic_scripts_desc",
        InDepth,
        &[
            step!("register_script", Settings, Read, None),
            step!("bind_script", Summary, Read, None)
        ]
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    /// Given 단축키가 미지정인 단계, When 단축키 자리 문구 키를 고르면, Then 분할 단계만 명령 팔레트를 가리키는
    /// 키를 쓰고 다른 단계는 기존 미지정 키를 쓴다. 두 키 모두 모든 내장 언어 파일에 있다.
    #[test]
    fn only_the_split_step_points_an_unset_shortcut_at_the_palette() {
        let mut split_steps = 0;
        let mut other_steps = 0;
        for step in all_topics().iter().flat_map(|topic| topic.steps) {
            if step.id == "split_pane" {
                split_steps += 1;
                assert_eq!(step.binding_unset_key(), "tutorial.binding_unset_palette");
            } else {
                other_steps += 1;
                assert_eq!(
                    step.binding_unset_key(),
                    "tutorial.binding_unset",
                    "{}",
                    step.id
                );
            }
        }
        assert_eq!(split_steps, 1, "분할 단계는 하나다");
        assert!(other_steps > 0, "다른 단계도 있다");
        for code in tasty_i18n::BUILTIN_CODES {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join_local(format!("../../lang/{code}.toml"));
            let doc: toml::Value =
                toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for key in ["binding_unset", "binding_unset_palette"] {
                assert!(doc["tutorial"].get(key).is_some(), "{code} tutorial.{key}");
            }
        }
    }

    #[test]
    fn catalog_ids_and_translation_keys_are_valid() {
        let mut ids = std::collections::HashSet::new();
        for topic in all_topics() {
            assert!(ids.insert(topic.id));
            let mut steps = std::collections::HashSet::new();
            assert!(!topic.steps.is_empty());
            for step in topic.steps {
                assert!(steps.insert(step.id));
                for code in tasty_i18n::BUILTIN_CODES {
                    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join_local(format!("../../lang/{code}.toml"));
                    let source = std::fs::read_to_string(&path).unwrap();
                    let doc: toml::Value = toml::from_str(&source).unwrap();
                    for key in [
                        topic.title_key,
                        topic.desc_key,
                        step.title_key,
                        step.body_key,
                    ] {
                        assert!(
                            doc["tutorial"]
                                .get(key.strip_prefix("tutorial.").unwrap())
                                .is_some(),
                            "{key}"
                        );
                    }
                }
            }
        }
    }
}
