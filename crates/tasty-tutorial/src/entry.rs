//! Built-in and plugin-owned topics share progress IDs and picker navigation.
use crate::catalog::{Branch, Requirement, Step, Track};
use crate::{MarkerTarget, TutorialRuntime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginGuide {
    pub order: u16,
    pub owner: String,
    pub title_key: String,
    pub body_key: String,
}

pub struct Entry<'a> {
    pub id: &'a str,
    pub revision: u32,
    pub title_key: &'a str,
    pub description: &'a str,
    pub steps: &'static [Step],
    pub branches: &'static [Branch],
    pub track: Track,
    pub plugin: Option<&'a PluginGuide>,
    pub visible: bool,
}

impl Entry<'_> {
    pub fn progress_key(&self) -> String {
        match self.plugin {
            Some(plugin) => format!("plugin/{}", plugin.owner),
            None => self.id.to_owned(),
        }
    }
}

const PLUGIN_STEPS: &[Step] = &[Step {
    id: "read",
    target: MarkerTarget::Summary,
    title_key: "",
    body_key: "",
    requirement: Requirement::Read,
    action: None,
    card: crate::Card::Callout,
}];

impl TutorialRuntime {
    pub fn entry(&self, index: usize) -> Entry<'_> {
        if let Some(topic) = self.topics.get(index) {
            return Entry {
                id: topic.id,
                revision: topic.revision,
                title_key: topic.title_key,
                description: topic.desc_key,
                steps: topic.steps,
                branches: topic.branches,
                track: topic.track,
                plugin: None,
                visible: true,
            };
        }
        let (guide, enabled) = &self.plugin_guides[index - self.topics.len()];
        Entry {
            id: &guide.owner,
            revision: 1,
            title_key: &guide.title_key,
            description: &guide.owner,
            steps: PLUGIN_STEPS,
            branches: &[],
            track: Track::Custom,
            plugin: Some(guide),
            visible: *enabled,
        }
    }

    // Keep slot numbers stable until this View closes: pending writer receipts carry those numbers.
    pub fn set_plugin_guides(&mut self, guides: &[PluginGuide]) {
        for (_, visible) in &mut self.plugin_guides {
            *visible = false;
        }
        for guide in guides {
            if let Some((old, visible)) = self
                .plugin_guides
                .iter_mut()
                .find(|(old, _)| old.owner == guide.owner)
            {
                old.clone_from(guide);
                *visible = true;
            } else {
                self.plugin_guides.push((guide.clone(), true));
                self.progress.push(Default::default());
                self.catalog_loaded = false;
            }
        }
        if self.active.is_some_and(|a| !self.entry(a.topic).visible) {
            self.interrupt();
        }
        if self.pending_start.is_some_and(|i| !self.entry(i).visible) {
            self.pending_start = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::all_topics;
    #[test]
    fn refreshing_plugins_keeps_progress_attached_to_its_provider() {
        let mut runtime = TutorialRuntime::default();
        let guide = |owner: &str| PluginGuide {
            order: 0,
            owner: owner.into(),
            title_key: "title".into(),
            body_key: "body".into(),
        };
        let md = guide("com.tasty.markdown");
        let html = guide("com.tasty.html");
        let first = all_topics().len();
        runtime.set_plugin_guides(&[md.clone(), html.clone()]);
        runtime.request_start(first);
        runtime.start_pending();
        assert!(runtime.advance());
        runtime.set_plugin_guides(std::slice::from_ref(&html));
        assert!(!runtime.entry(first).visible);
        runtime.request_start(first);
        assert!(runtime.pending_start.is_none());
        runtime.set_plugin_guides(&[html, md]);
        assert!(runtime.progress[first].completed);
        assert_eq!(
            runtime.entry(first).progress_key(),
            "plugin/com.tasty.markdown"
        );
        assert!(!runtime.progress[first + 1].completed);
    }
}
