//! 포인터 영역 없이 egui popup id만 남기는 자식 팝업 목록. rect 등록부(`child_overlay_registry_id`)와 따로 두어
//! 바깥 누름·포인터 대상 판정이 읽지 않는다. 열림은 읽을 때 egui `is_popup_open`으로 본다. 상자와 배치 범위 밖으로
//! 나올 수 있는 자식(파일 선택기 숨은 경로 메뉴)이 쓴다.

use super::PopupInstanceId;

fn registry_id() -> egui::Id {
    egui::Id::unique("popup.child_popup_id_registry")
}

type ChildPopupIdMap = std::collections::HashMap<(PopupInstanceId, &'static str), egui::Id>;

/// `instance`의 자식 팝업 id를 보고한다. None이면 지운다.
pub(crate) fn report_child_popup_id(
    ctx: &egui::Context,
    instance: PopupInstanceId,
    key: &'static str,
    popup: Option<egui::Id>,
) {
    let id = registry_id();
    ctx.memory_mut(|m| {
        let mut map: ChildPopupIdMap = m.data.get_temp(id).unwrap_or_default();
        match popup {
            Some(p) => {
                map.insert((instance, key), p);
            }
            None => {
                map.remove(&(instance, key));
            }
        }
        m.data.insert_temp(id, map);
    });
}

/// `open`이 거짓인 인스턴스의 항목을 지운다.
pub(super) fn retain(ctx: &egui::Context, open: impl Fn(PopupInstanceId) -> bool) {
    let id = registry_id();
    ctx.memory_mut(|m| {
        let Some(mut map) = m.data.get_temp::<ChildPopupIdMap>(id) else {
            return;
        };
        let before = map.len();
        map.retain(|(owner, _), _| open(*owner));
        if map.len() != before {
            m.data.insert_temp(id, map);
        }
    });
}

/// `instance`의 등록 자식(rect 등록부와 이 목록)의 egui popup id.
fn child_ids(ctx: &egui::Context, instance: PopupInstanceId) -> Vec<egui::Id> {
    let overlay = super::child_overlay_registry_id();
    ctx.memory(|m| {
        let rects = m
            .data
            .get_temp::<super::ChildOverlayMap>(overlay)
            .unwrap_or_default();
        let ids = m
            .data
            .get_temp::<ChildPopupIdMap>(registry_id())
            .unwrap_or_default();
        rects
            .into_iter()
            .filter(|((owner, _), _)| *owner == instance)
            .map(|(_, (id, _))| id)
            .chain(
                ids.into_iter()
                    .filter(|((owner, _), _)| *owner == instance)
                    .map(|(_, id)| id),
            )
            .collect()
    })
}

/// `instance`의 등록 자식이 그려진 Foreground Area의 id. 자식 팝업은 egui popup id가 Area id이고, 마지막 패스에 그린
/// 하위 메뉴 상자(`menu_boxes`)는 얕은 상자부터 그 뒤에 온다.
pub(super) fn child_layer_ids(ctx: &egui::Context, instance: PopupInstanceId) -> Vec<egui::Id> {
    let mut ids = child_ids(ctx, instance);
    let boxes = super::menu_boxes::boxes(ctx, instance);
    ids.extend(boxes.into_iter().map(|b| b.0));
    ids
}

/// `instance`의 등록 자식 팝업 가운데 지금 egui 에서 열린 것이나 열린 하위 메뉴가 있는지. 사각형만 남은 등록은 열림이
/// 아니다. Esc 중앙 단계의 (c)와 하위 화면 갈래가 본문 전에 같은 값으로 읽는다(앞 패스 끝의 열림이다).
pub(crate) fn child_popup_open(ctx: &egui::Context, instance: PopupInstanceId) -> bool {
    let ids = child_ids(ctx, instance);
    ids.iter().any(|id| egui::Popup::is_id_open(ctx, *id))
        || super::menu_boxes::submenu_open(ctx, instance)
}

#[cfg(test)]
/// 시험이 자식 팝업 id 목록을 본다.
pub(crate) fn child_popup_ids(
    ctx: &egui::Context,
) -> Vec<((PopupInstanceId, &'static str), egui::Id)> {
    let id = registry_id();
    ctx.memory(|m| {
        m.data
            .get_temp::<ChildPopupIdMap>(id)
            .unwrap_or_default()
            .into_iter()
            .collect()
    })
}

#[cfg(test)]
/// 시험이 rect 등록부 항목 하나(egui popup id, 영역)를 본다.
pub(crate) fn child_overlay_entry(
    ctx: &egui::Context,
    instance: PopupInstanceId,
    overlay_key: &'static str,
) -> Option<(egui::Id, egui::Rect)> {
    let id = super::child_overlay_registry_id();
    ctx.memory(|m| {
        m.data
            .get_temp::<super::ChildOverlayMap>(id)
            .unwrap_or_default()
            .get(&(instance, overlay_key))
            .copied()
    })
}
/// 이 egui 컨텍스트에서 `instance`를 처음 그리는지. 창을 없앴다가 다시 열면 컨텍스트가 새것이라 열려 있던
/// 드롭다운도 사라진다. 본문은 이 값으로 인스턴스에 남은 드롭다운을 한 번만 되살린다.
pub(super) fn first_draw_in_context(
    ctx: &egui::Context,
    popup: super::PopupId,
    instance: PopupInstanceId,
) -> bool {
    let key = egui::Id::unique("popup.drawn_in_context").with(popup);
    ctx.data_mut(|d| {
        let first = d.get_temp::<PopupInstanceId>(key) != Some(instance);
        d.insert_temp(key, instance);
        first
    })
}
