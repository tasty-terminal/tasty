//! Stable tutorial content identifiers; display order is independent of saved progress.
use crate::lesson::{Card, CommandStep, Scene};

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
    /// 갈래가 있는 주제의 첫 단계. 갈래를 고르면 그 갈래의 첫 단계로 간다.
    ChooseBranch,
    /// 이 컴퓨터가 구성된 마스터인지 본다. 구성된 마스터이거나 마스터가 아니면 넘어갈 수 있다. 연결된 노드가 없는
    /// 마스터면 넘어가지 않는다.
    FindMaster,
    /// 고른 프로필의 상대가 구성된 마스터인지 묻는다. 이 컴퓨터가 구성된 마스터면 건너뛴다.
    ConfirmMaster,
    /// 쓸 수 있는 attach 프로필이 하나 이상 있다.
    AttachProfile,
    /// 이 컴퓨터가 아닌 머신이 하나 이상 등록돼 있다.
    RegisteredMachine,
    /// 이 컴퓨터의 역할이 마스터다.
    MasterRole,
    /// 이 컴퓨터가 마스터이고 연결된 다른 노드가 있다.
    ConfiguredNetwork,
    RunnerOn,
    /// 이 단계에 들어온 뒤 [`crate::PRACTICE_RUN_NAME`] 이름의 실행이 새로 생겼다.
    NewRun,
    /// 그 새 실행이 성공으로 끝났다.
    RunSucceeded,
}

pub struct Step {
    pub id: &'static str,
    pub target: MarkerTarget,
    pub title_key: &'static str,
    pub body_key: &'static str,
    pub requirement: Requirement,
    pub action: Option<&'static str>,
    pub card: Card,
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

/// 갈래를 중단했다가 다시 시작할 때의 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchResume {
    /// 갈래의 첫 단계. 연습 공간의 ID를 되살릴 수 없는 갈래가 쓴다.
    FirstStep,
    /// 보던 단계.
    SameStep,
}

/// 주제의 `steps` 안에서 갈래 하나가 차지하는 구간. `start`부터 다음 갈래의 `start` 앞까지다.
pub struct Branch {
    pub id: &'static str,
    pub title_key: &'static str,
    pub desc_key: &'static str,
    pub start: usize,
    pub resume: BranchResume,
}

pub struct Topic {
    pub track: Track,
    pub id: &'static str,
    pub revision: u32,
    pub title_key: &'static str,
    pub desc_key: &'static str,
    pub steps: &'static [Step],
    /// 비어 있으면 `steps` 전체가 한 줄이다. 있으면 `steps[0]`이 갈래를 고르는 단계이고 첫 갈래는 1에서 시작한다.
    pub branches: &'static [Branch],
}

/// `step`이 속한 구간. 갈래를 고르는 단계는 혼자 한 구간이다.
pub(crate) fn segment(steps: &[Step], branches: &[Branch], step: usize) -> std::ops::Range<usize> {
    let start = branches
        .iter()
        .map(|branch| branch.start)
        .rfind(|start| *start <= step)
        .unwrap_or(0);
    let end = branches
        .iter()
        .map(|branch| branch.start)
        .find(|start| *start > step)
        .unwrap_or(steps.len());
    start..end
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
            card: Card::Callout,
        }
    };
}

/// 네트워크 주제의 단계. 갈래들이 문구를 함께 쓰므로 키를 id와 따로, 찾을 수 있게 전체를 적는다.
macro_rules! net {
    ($id:literal, $target:ident, $req:ident, $title:literal, $body:literal, $card:expr) => {
        Step {
            id: $id,
            target: MarkerTarget::$target,
            title_key: $title,
            body_key: $body,
            requirement: Requirement::$req,
            action: None,
            card: $card,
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
            branches: &[],
        }
    };
}

/// 갈래마다 첫 단계의 번호.
const NETWORK_READY: usize = 1;
const NETWORK_SETUP: usize = NETWORK_READY + 8;
const NETWORK_SINGLE: usize = NETWORK_SETUP + 11;

const NETWORK_STEPS: &[Step] = &[
    net!(
        "choose",
        Summary,
        ChooseBranch,
        "tutorial.net_choose_title",
        "tutorial.net_choose_body",
        Card::Situation
    ),
    // 네트워크를 이미 구성했다.
    net!(
        "ready_find",
        Summary,
        FindMaster,
        "tutorial.net_find_title",
        "tutorial.net_find_body",
        Card::Find
    ),
    net!(
        "ready_confirm",
        Summary,
        ConfirmMaster,
        "tutorial.net_confirm_title",
        "tutorial.net_confirm_body",
        Card::Profile
    ),
    net!(
        "ready_prepare",
        Summary,
        Prepare,
        "tutorial.step_prepare_title",
        "tutorial.net_prepare_body",
        Card::Prepare
    ),
    net!(
        "ready_center",
        Summary,
        Read,
        "tutorial.net_pic_center_title",
        "tutorial.net_pic_center_body",
        Card::Callout
    ),
    net!(
        "ready_runner",
        Surface,
        RunnerOn,
        "tutorial.net_runner_title",
        "tutorial.net_runner_body",
        Card::Command(CommandStep::Runner)
    ),
    net!(
        "ready_hand",
        Surface,
        NewRun,
        "tutorial.net_hand_title",
        "tutorial.net_hand_body",
        Card::Command(CommandStep::Hand)
    ),
    net!(
        "ready_where",
        Surface,
        RunSucceeded,
        "tutorial.net_where_title",
        "tutorial.net_where_body",
        Card::Command(CommandStep::Where)
    ),
    net!(
        "ready_wrap",
        Summary,
        Read,
        "tutorial.net_wrap_title",
        "tutorial.net_wrap_body",
        Card::Callout
    ),
    // 컴퓨터는 여러 대지만 구성은 아직이다.
    net!(
        "setup_intro",
        Summary,
        Read,
        "tutorial.net_intro_title",
        "tutorial.net_intro_body",
        Card::Callout
    ),
    net!(
        "setup_prepare",
        Summary,
        Prepare,
        "tutorial.step_prepare_title",
        "tutorial.step_prepare_body",
        Card::Prepare
    ),
    net!(
        "setup_profile",
        Tools,
        AttachProfile,
        "tutorial.net_profile_title",
        "tutorial.net_profile_body",
        Card::Command(CommandStep::Connection)
    ),
    net!(
        "setup_register",
        Surface,
        RegisteredMachine,
        "tutorial.net_register_title",
        "tutorial.net_register_body",
        Card::Command(CommandStep::Register)
    ),
    net!(
        "setup_role",
        Surface,
        MasterRole,
        "tutorial.net_role_title",
        "tutorial.net_role_body",
        Card::Command(CommandStep::Role)
    ),
    net!(
        "setup_configure",
        Surface,
        ConfiguredNetwork,
        "tutorial.net_configure_title",
        "tutorial.net_configure_body",
        Card::Command(CommandStep::Configure)
    ),
    net!(
        "setup_center",
        Summary,
        Read,
        "tutorial.net_pic_center_title",
        "tutorial.net_pic_center_body",
        Card::Callout
    ),
    net!(
        "setup_runner",
        Surface,
        RunnerOn,
        "tutorial.net_runner_title",
        "tutorial.net_runner_body",
        Card::Command(CommandStep::Runner)
    ),
    net!(
        "setup_hand",
        Surface,
        NewRun,
        "tutorial.net_hand_title",
        "tutorial.net_hand_body",
        Card::Command(CommandStep::Hand)
    ),
    net!(
        "setup_where",
        Surface,
        RunSucceeded,
        "tutorial.net_where_title",
        "tutorial.net_where_body",
        Card::Command(CommandStep::Where)
    ),
    net!(
        "setup_wrap",
        Summary,
        Read,
        "tutorial.net_wrap_title",
        "tutorial.net_wrap_body",
        Card::Callout
    ),
    // 이 컴퓨터 한 대뿐이다.
    net!(
        "single_center",
        Summary,
        Read,
        "tutorial.net_pic_center_title",
        "tutorial.net_pic_center_body",
        Card::Picture(Scene::Center)
    ),
    net!(
        "single_join",
        Summary,
        Read,
        "tutorial.net_pic_join_title",
        "tutorial.net_pic_join_body",
        Card::Picture(Scene::Join)
    ),
    net!(
        "single_hand",
        Summary,
        Read,
        "tutorial.net_pic_hand_title",
        "tutorial.net_pic_hand_body",
        Card::Picture(Scene::Hand)
    ),
    net!(
        "single_result",
        Summary,
        Read,
        "tutorial.net_pic_result_title",
        "tutorial.net_pic_result_body",
        Card::Picture(Scene::Result)
    ),
];

const NETWORK_BRANCHES: &[Branch] = &[
    Branch {
        id: "ready",
        title_key: "tutorial.net_branch_ready_title",
        desc_key: "tutorial.net_branch_ready_desc",
        start: NETWORK_READY,
        resume: BranchResume::FirstStep,
    },
    Branch {
        id: "setup",
        title_key: "tutorial.net_branch_setup_title",
        desc_key: "tutorial.net_branch_setup_desc",
        start: NETWORK_SETUP,
        resume: BranchResume::FirstStep,
    },
    Branch {
        id: "single",
        title_key: "tutorial.net_branch_single_title",
        desc_key: "tutorial.net_branch_single_desc",
        start: NETWORK_SINGLE,
        resume: BranchResume::SameStep,
    },
];

static TOPICS: [Topic; 12] = [
    Topic {
        id: "basics",
        track: Track::Basic,
        revision: 2,
        title_key: "tutorial.topic_basics_title",
        desc_key: "tutorial.topic_basics_desc",
        steps: BASICS_STEPS,
        branches: &[],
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
        branches: &[],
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
    Topic {
        track: Track::InDepth,
        id: "network",
        revision: 1,
        title_key: "tutorial.topic_network_title",
        desc_key: "tutorial.topic_network_desc",
        steps: NETWORK_STEPS,
        branches: NETWORK_BRANCHES,
    },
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
            let branch_keys = topic
                .branches
                .iter()
                .flat_map(|branch| [branch.title_key, branch.desc_key]);
            for code in tasty_i18n::BUILTIN_CODES {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join_local(format!("../../lang/{code}.toml"));
                let doc: toml::Value =
                    toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                for key in branch_keys.clone() {
                    let found = doc["tutorial"].get(key.strip_prefix("tutorial.").unwrap());
                    assert!(found.is_some(), "{code} {key}");
                }
            }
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
