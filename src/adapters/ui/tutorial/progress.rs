//! View requests and receipts only; the state.db writer owned by AppServices runs them.
use crate::app::tutorial_progress::{Receipt, Reply, Save};
use tasty_tutorial::{TutorialRuntime, all_topics};

/// 이름을 바꾼 단계의 저장값(state.db `resume_step`)을 지금 단계 id로 옮긴다: (주제, 저장된 id, 지금 id).
/// 이름을 바꾸기 전 판이 state.db에 저장한 `resume_step`을 읽어, 그 단계에서 멈춘 사용자가 같은 단계에서 이어 보게
/// 하려고 남긴다. 저장된 사용자 데이터를 읽을 때만 쓰고, 저장은 늘 지금 id로 한다.
const RENAMED_STEPS: &[(&str, &str, &str)] = &[("pipeline", "inspect_dag", "inspect_workflow")];

fn current_step_id<'a>(topic: &str, stored: &'a str) -> &'a str {
    RENAMED_STEPS
        .iter()
        .find(|(t, old, _)| *t == topic && *old == stored)
        .map_or(stored, |(_, _, new)| *new)
}

struct Pending {
    topic: Option<usize>,
    generations: Vec<u64>,
    receipt: Receipt,
}
pub(crate) struct History {
    pub(crate) client: crate::app::tutorial_progress::Client,
    pending_progress: std::collections::VecDeque<Pending>,
    progress_generations: Vec<u64>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            client: Default::default(),
            pending_progress: Default::default(),
            progress_generations: vec![0; all_topics().len()],
        }
    }
}

impl History {
    pub(super) fn open_catalog(&mut self, tour: &mut TutorialRuntime) {
        if let Some(active) = tour.active {
            tour.interrupt();
            self.save_progress(tour, active.topic);
        }
        self.load_progress(tour);
    }

    pub(super) fn loading(&self) -> bool {
        self.pending_progress
            .iter()
            .any(|pending| pending.topic.is_none())
    }

    pub fn load_progress(&mut self, tour: &mut TutorialRuntime) {
        if self.loading() {
            return;
        }
        tour.catalog_loaded = true;
        for topic in 0..tour.progress.len() {
            if tour.progress[topic].dirty {
                self.save_progress(tour, topic);
            }
        }
        if self.pending_progress.len() >= 32 {
            tour.save_error = true;
            return;
        }
        self.progress_generations.resize(tour.progress.len(), 0);
        let topics = (0..tour.progress.len())
            .map(|i| {
                let entry = tour.entry(i);
                (entry.progress_key(), entry.revision)
            })
            .collect();
        match self.client.load(topics) {
            Ok(receipt) => self.pending_progress.push_back(Pending {
                topic: None,
                generations: self.progress_generations.clone(),
                receipt,
            }),
            Err(error) => {
                tracing::warn!(%error, "tutorial load admission failed");
                tour.save_error = true;
            }
        }
    }
    pub fn save_progress(&mut self, tour: &mut TutorialRuntime, topic: usize) {
        self.progress_generations.resize(tour.progress.len(), 0);
        tour.progress[topic].dirty = true;
        self.progress_generations[topic] = self.progress_generations[topic].wrapping_add(1);
        if self.pending_progress.len() >= 32 {
            tour.save_error = true;
            return;
        }
        let definition = tour.entry(topic);
        let progress = &tour.progress[topic];
        let save = Save {
            topic: definition.progress_key(),
            revision: definition.revision,
            step: definition.steps[progress.resume].id,
            completed: progress.completed,
            expected: progress.row_version,
        };
        match self.client.save(save) {
            Ok(receipt) => self.pending_progress.push_back(Pending {
                topic: Some(topic),
                generations: vec![self.progress_generations[topic]],
                receipt,
            }),
            Err(error) => {
                tracing::warn!(%error, "tutorial save admission failed");
                tour.save_error = true;
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn pending_progress_is_empty(&self) -> bool {
        self.pending_progress.is_empty()
    }
    pub(crate) fn poll_progress(&mut self, tour: &mut TutorialRuntime) -> bool {
        let mut changed = false;
        while let Some(pending) = self.pending_progress.front() {
            let Some(result) = pending.receipt.try_take() else {
                break;
            };
            let pending = self.pending_progress.pop_front().expect("progress receipt");
            match result {
                Ok(Reply::Loaded(records)) => {
                    for (topic, record) in records.into_iter().enumerate() {
                        if tour.progress[topic].dirty
                            || self.progress_generations[topic] != pending.generations[topic]
                        {
                            continue;
                        }
                        let definition = tour.entry(topic);
                        let steps = definition.steps;
                        let stored = record
                            .resume_step
                            .as_deref()
                            .map(|step| current_step_id(&definition.progress_key(), step));
                        let progress = &mut tour.progress[topic];
                        progress.completed = record.completed;
                        progress.started = record.resume_step.is_some();
                        progress.row_version = record.version;
                        progress.resume = steps
                            .iter()
                            .position(|step| Some(step.id) == stored)
                            .unwrap_or(0);
                    }
                    tour.save_error = tour.progress.iter().any(|progress| progress.dirty);
                }
                Ok(Reply::Saved { record, updated }) => {
                    let topic = pending.topic.expect("save reply");
                    let progress = &mut tour.progress[topic];
                    progress.completed |= record.completed;
                    if updated {
                        progress.row_version = record.version;
                    }
                    if self.progress_generations[topic] == pending.generations[0] {
                        progress.dirty = false;
                    }
                    tour.save_error = tour.progress.iter().any(|progress| progress.dirty)
                        && self.pending_progress.is_empty();
                }
                Err(error) => {
                    tracing::warn!(%error, "tutorial persistence failed");
                    tour.save_error = true;
                }
            }
            changed = true;
        }
        changed
    }
}
