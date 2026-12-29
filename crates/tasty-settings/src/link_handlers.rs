use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LinkHandler {
    pub schemes: String,
    pub workspace: String,
    pub category: String,
    pub action: String,
    pub program: String,
    pub label: String,
}

impl Default for LinkHandler {
    fn default() -> Self {
        Self {
            schemes: "http, https".into(),
            workspace: String::new(),
            category: String::new(),
            action: "system".into(),
            program: String::new(),
            label: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkAction {
    System,
    Clipboard,
    Ask,
    Program(String),
}

#[derive(Debug, Default)]
pub struct LinkChoices {
    pub default: Option<LinkAction>,
    pub programs: Vec<(String, String)>,
}

impl LinkChoices {
    pub fn resolve(rules: &[LinkHandler], uri: &str, workspace: &str, category: &str) -> Self {
        let mut choices = Self::default();
        let Some((scheme, _)) = uri.split_once(':') else {
            return choices;
        };
        let mut best = None;
        for rule in rules {
            if !rule
                .schemes
                .split(',')
                .any(|s| s.trim().eq_ignore_ascii_case(scheme))
                || (!rule.workspace.is_empty() && rule.workspace != workspace)
                || (!rule.category.is_empty() && rule.category != category)
            {
                continue;
            }
            let action = match rule.action.as_str() {
                "system" => LinkAction::System,
                "clipboard" => LinkAction::Clipboard,
                "ask" => LinkAction::Ask,
                "program" if !rule.program.trim().is_empty() => {
                    if !choices
                        .programs
                        .iter()
                        .any(|(_, path)| path == &rule.program)
                    {
                        let label = if rule.label.trim().is_empty() {
                            &rule.program
                        } else {
                            &rule.label
                        };
                        choices.programs.push((label.clone(), rule.program.clone()));
                    }
                    LinkAction::Program(rule.program.clone())
                }
                _ => continue,
            };
            // Keep the first default at each scope and offer the other programs in the menu.
            let rank = (!rule.workspace.is_empty(), !rule.category.is_empty());
            if best.is_none_or(|previous| rank > previous) {
                best = Some(rank);
                choices.default = Some(action);
            }
        }
        choices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_overrides_category_and_global_programs_remain_available() {
        let rules = [
            LinkHandler {
                action: "ask".into(),
                ..Default::default()
            },
            LinkHandler {
                action: "program".into(),
                program: "Chrome".into(),
                ..Default::default()
            },
            LinkHandler {
                action: "program".into(),
                program: "Firefox".into(),
                category: "work".into(),
                ..Default::default()
            },
            LinkHandler {
                action: "clipboard".into(),
                workspace: "C".into(),
                ..Default::default()
            },
            LinkHandler {
                workspace: "A".into(),
                ..Default::default()
            },
        ];
        let resolve = |ws, cat| LinkChoices::resolve(&rules, "HTTPS://example.org", ws, cat);
        assert_eq!(resolve("A", "work").default, Some(LinkAction::System));
        assert_eq!(
            resolve("B", "work").default,
            Some(LinkAction::Program("Firefox".into()))
        );
        assert_eq!(resolve("C", "work").default, Some(LinkAction::Clipboard));
        assert_eq!(resolve("C", "work").programs.len(), 2);
        assert_eq!(resolve("B", "").default, Some(LinkAction::Ask));
        assert_eq!(resolve("B", "").programs.len(), 1);
        assert!(
            LinkChoices::resolve(&rules, "ftp://x", "C", "work")
                .default
                .is_none()
        );
    }
}
