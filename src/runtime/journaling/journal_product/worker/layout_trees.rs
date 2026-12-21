//! Inspect committed trees on the journal thread without allocating a session or opening a PTY.
use super::*;
use crate::runtime::journaling::journal_product::{EngineBinding, LayoutCut, view_record};
use serde_json::{Value, json};

pub(super) fn read(
    executor: &Executor<StructureDecider>,
    home: &std::path::Path,
    cuts: Vec<LayoutCut>,
) -> Result<ResultValue, String> {
    let inner = executor.inner.lock().map_err(|e| e.to_string())?;
    let mut trees = Vec::with_capacity(cuts.len());
    for cut in cuts {
        let stream = cut.layout.stream_name();
        let Some(model) = inner.state.streams.get(&stream) else {
            return Ok(ResultValue::LayoutTrees(None));
        };
        if model.engine_retired
            || model.engine_incarnation != cut.incarnation
            || model.applied.revision != cut.revision
        {
            return Ok(ResultValue::LayoutTrees(None));
        }
        let binding = EngineBinding {
            journal_id: inner.store.journal_id().to_owned(),
            stream,
            incarnation: cut.incarnation,
            runtime_epoch: inner.epoch.0,
            published_cut: model.applied.batch,
            revision: cut.revision,
        };
        let selection = view_record::inspect(&inner.store, home, &binding)?;
        trees.push((cut.layout, rows(model, selection)?));
    }
    Ok(ResultValue::LayoutTrees(Some(trees)))
}

fn rows(
    model: &tasty_core::JournalModel,
    view: Option<crate::core::layout_persistence::import::ImportedView>,
) -> Result<Vec<Value>, String> {
    let mut core = tasty_core::CoreState::new_base();
    tasty_core::projection::bootstrap::initialize(&mut core, model).map_err(|e| e.to_string())?;
    let mut presentation = tasty_model::StructurePresentationSnapshot::default();
    if let Some(view) = view {
        presentation.panes.extend(view.focused_panes);
        presentation.selected_tabs.extend(view.active_tabs);
        presentation.surfaces.extend(view.selected_surfaces);
    }
    Ok(core
        .workspaces()
        .into_iter()
        .map(|ws| {
            let mut row = ws.to_tree_json(&presentation, &|id| {
                let kind = model.surfaces.get(&id).map(|s| s.kind.as_str());
                let label = match kind {
                    Some("terminal") => "Terminal",
                    Some("explorer") => "Explorer",
                    Some("empty") => "Empty",
                    Some("workflow_graph") => "Workflow",
                    Some("child_graph") => "Child graph",
                    Some(_) => "Remote",
                    None => "Pending",
                };
                json!({"id":id,"type":label,"kind":kind,"process":null,"title":null,"busy":false})
            });
            row["active"] = json!(false);
            row["busy"] = json!(false);
            row["busy_count"] = json!(0);
            crate::adapters::ipc::handler::structure::tree_busy::annotate_tree_busy(
                &mut row,
                &|_| false,
                &|_, _| {},
            );
            row
        })
        .collect())
}
