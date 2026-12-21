//! 메뉴 하나의 활성 행과 열린 하위 메뉴. 키와 포인터가 이 상태를 바꾸고, 본문은 이 상태대로 그린다.

use tasty_type_appearance::motion::Millis;

use super::{MenuBody, MenuPress, MenuStep, place_id, submenu};

/// 부모 행에 머문 포인터가 하위 메뉴를 열기까지, 하위 상자로 가던 포인터가 지나던 행을 활성으로 만들기까지의 시간.
const REST: Millis = Millis(tasty_design_tokens::generated::semantic::MOTION_UI_MED);

/// 메뉴의 활성 행과 열린 하위 메뉴. 활성 행은 키와 포인터가 함께 옮기며 메뉴 전체에서 한 행이다.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuMark {
    /// 활성 행까지의 식별자([`super::MenuBodyRow::id`]). 최상위 행부터 단계마다 하나다. 활성 행이 없으면 비어 있다.
    pub(super) path: Vec<egui::Id>,
    /// `path`를 따라 열린 하위 메뉴 수. 하위 메뉴가 열렸지만 그 안에 활성 행이 없으면 `path` 길이와 같다.
    pub(super) open: usize,
    /// 마지막으로 본 포인터 자리. 여기서 움직여야 행을 활성으로 만든다.
    pointer: Option<egui::Pos2>,
    /// 포인터가 마지막으로 움직인 상자의 단계와 행.
    over: Option<(usize, Option<egui::Id>)>,
    apex: Option<Apex>,
    wait: Option<Wait>,
    /// 마지막으로 그린 상자. 최상위부터다.
    pub(super) drawn: Vec<DrawnBox>,
}

/// 포인터가 부모 행에 마지막으로 있던 자리. 하위 상자로 가는 이동인지 여기서 잰다.
#[derive(Clone, Debug, PartialEq)]
struct Apex {
    at: egui::Pos2,
    row: Vec<egui::Id>,
}

/// 포인터가 한 행에 머물기를 기다린다.
#[derive(Clone, Debug, PartialEq)]
struct Wait {
    /// egui 시계의 초.
    until: f64,
    then: Then,
}

#[derive(Clone, Debug, PartialEq)]
enum Then {
    /// 이 부모의 하위 메뉴를 연다.
    Open(Vec<egui::Id>),
    /// 하위 상자로 가던 포인터가 멈춘 이 행을 활성으로 만든다.
    Mark(Vec<egui::Id>, egui::Pos2),
}

/// 마지막으로 그린 상자 하나.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DrawnBox {
    /// 이 상자를 연 부모까지의 식별자. 최상위 상자는 비어 있다.
    pub(super) parent: Vec<egui::Id>,
    pub(super) layer: egui::LayerId,
    /// 테두리를 포함한 바깥 사각형.
    pub(super) rect: egui::Rect,
    /// 행이 놓이는 자리의 높이.
    pub(super) height: f32,
    /// 이 상자의 활성 행이나 열린 부모.
    pub(super) kept: Option<egui::Id>,
    /// `kept`의 번호.
    pub(super) row: Option<usize>,
    /// `kept`가 활성 행이다. 거짓이면 열린 부모다.
    pub(super) marked: bool,
    pub(super) offset: f32,
    /// 이번 패스에 사용자가 이 목록을 스크롤했다.
    pub(super) scrolled: bool,
    /// 스크롤로 가려 한 부분도 보이지 않는 행.
    pub(super) hidden: Vec<egui::Id>,
    /// 포인터 아래의 행. 비활성 행도 센다.
    pub(super) hovered: Option<usize>,
    /// 이번 패스에 그린 자리로 잰 포인터 아래의 행. 목록이 바뀐 패스에도 맞다. `hovered`는 egui가 앞 패스의 자리로 정한다.
    pub(super) under: Option<usize>,
    /// 이번 패스에 클릭한 행.
    pub(super) clicked: Option<usize>,
}

/// 키를 반영한 결과.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Keyed {
    /// 활성 행을 실행한다. 그 행이 보이지 않으면 보여 주기만 한다.
    pub(super) run: bool,
    /// 활성 행을 보여 준다.
    pub(super) reveal: bool,
    /// 메뉴가 쓴 누름이 있다. 그 패스의 포인터는 다음 이동의 기준으로만 쓴다.
    pub(super) used: bool,
}

impl MenuMark {
    /// 활성 행이 없는 새 메뉴. 지금 포인터 아래에서 열려도 포인터가 움직이기 전에는 행을 활성으로 만들지 않는다.
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            pointer: ctx.input(|i| i.pointer.latest_pos()),
            ..Self::default()
        }
    }

    /// 단계마다 목록의 `path`번째 행을 따라간 행이 활성이고 하위 메뉴 `open`개가 열린 상태로 시작한다.
    /// 식별자가 없는 행에만 쓴다.
    pub fn at(ctx: &egui::Context, path: &[usize], open: usize) -> Self {
        Self {
            path: path.iter().map(|&row| place_id(row)).collect(),
            open,
            ..Self::new(ctx)
        }
    }

    /// 열린 하위 메뉴가 있는지.
    pub fn submenu_open(&self) -> bool {
        self.open > 0
    }

    /// 마지막 패스에 그린 하위 메뉴 상자의 레이어와 테두리를 포함한 사각형. 얕은 상자부터다. 그린 뒤에 포인터가 하위
    /// 메뉴를 열거나 접었으면 [`Self::submenu_open`]과 다르다.
    pub fn submenu_boxes(&self) -> impl Iterator<Item = (egui::LayerId, egui::Rect)> + '_ {
        self.drawn
            .iter()
            .skip(1)
            .map(|drawn| (drawn.layer, drawn.rect))
    }

    /// 상태를 바꾸고 포인터가 기다리던 일을 끝낸다.
    fn go(&mut self, path: Vec<egui::Id>, open: usize) {
        self.path = path;
        self.open = open;
        self.wait = None;
    }

    /// 가장 안쪽 하위 메뉴를 접고 그 부모를 활성으로 둔다.
    fn fold(&mut self) -> bool {
        let Some(open) = self.open.checked_sub(1) else {
            return false;
        };
        self.go(self.path[..=open].to_vec(), open);
        true
    }

    fn wait(&mut self, now: f64, then: Then) {
        self.wait = Some(Wait {
            until: now + REST.to_secs_f64(),
            then,
        });
    }

    /// 포인터가 상자를 벗어났거나 그 아래의 행이 스크롤됐다.
    fn leave(&mut self) {
        self.over = None;
        self.wait = None;
    }
}

impl MenuBody<'_> {
    /// 활성 행까지의 줄 번호. 지금 목록에 맞춰 `mark`를 고친다. 활성 행이 없어졌거나 고를 수 없으면 그 단계의 활성 행을
    /// 지우고, 열린 부모가 그렇게 되면 그 하위 메뉴를 접는다.
    pub(super) fn settle(&self, mark: &mut MenuMark) -> Vec<usize> {
        let mut at = Vec::new();
        for (level, id) in mark.path.iter().enumerate() {
            let Some(list) = (level <= mark.open).then(|| self.list(&at)).flatten() else {
                break;
            };
            let Some(row) = list.find(*id) else { break };
            at.push(row);
        }
        mark.path.truncate(at.len());
        let deepest = if self.list(&at).is_some() {
            at.len()
        } else {
            at.len().saturating_sub(1)
        };
        mark.open = mark.open.min(deepest);
        at
    }

    /// 누름을 도착한 순서로 반영한다.
    pub(super) fn press(&self, mark: &mut MenuMark, presses: &[MenuPress]) -> Keyed {
        let mut keyed = Keyed::default();
        for press in presses {
            let at = self.settle(mark);
            let level = at.len().saturating_sub(1);
            let Some(list) = self.list(&at[..level]) else {
                break;
            };
            match press.step {
                step @ (MenuStep::Next | MenuStep::Previous) => {
                    keyed.used = true;
                    let next = list.step(at.get(level).copied(), step == MenuStep::Next);
                    if let Some(id) = next.and_then(|row| list.row_id(row)) {
                        let mut path = mark.path[..level].to_vec();
                        path.push(id);
                        mark.go(path, level);
                    }
                }
                MenuStep::Run | MenuStep::Fold if press.repeat => {}
                MenuStep::Run if at.is_empty() => {}
                MenuStep::Run => {
                    keyed.used = true;
                    if self.list(&at).is_none() {
                        keyed.run = true;
                        break;
                    }
                    let hidden = mark.drawn.get(level).is_some_and(|drawn| {
                        drawn.parent == mark.path[..level]
                            && drawn.hidden.contains(&mark.path[level])
                    });
                    if hidden {
                        keyed.reveal = true;
                    } else {
                        self.enter(mark, &at);
                    }
                }
                MenuStep::Into => {
                    keyed.used = true;
                    if !at.is_empty() && self.list(&at).is_some() {
                        self.enter(mark, &at);
                    }
                }
                MenuStep::Back | MenuStep::Fold => keyed.used |= mark.fold(),
            }
        }
        keyed
    }

    /// 부모 `at`의 하위 메뉴를 열고 그 첫 실행 가능한 행을 활성으로 만든다.
    fn enter(&self, mark: &mut MenuMark, at: &[usize]) {
        let first = self
            .list(at)
            .and_then(|list| list.row_id(list.step(None, true)?));
        let mut path = mark.path.clone();
        let open = path.len();
        path.extend(first);
        mark.go(path, open);
    }

    /// 포인터를 활성 행과 열린 하위 메뉴에 반영하고 이번에 클릭해 고른 행을 돌려준다.
    pub(super) fn point(
        &self,
        ctx: &egui::Context,
        mark: &mut MenuMark,
        keyed: bool,
    ) -> Option<Vec<usize>> {
        let (now, pointer) = ctx.input(|i| (i.time, i.pointer.latest_pos()));
        self.scrolled(mark);
        let moved = !keyed && pointer != mark.pointer;
        mark.pointer = pointer;
        if moved {
            self.moved(ctx, mark, pointer, now);
        }
        let chosen = self.clicked(mark, pointer);
        self.rested(ctx, mark, now);
        if let Some(wait) = &mark.wait {
            let left = (wait.until - now).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        chosen
    }

    /// 사용자가 스크롤한 목록의 하위 메뉴를 접는다.
    fn scrolled(&self, mark: &mut MenuMark) {
        let Some(level) = mark.drawn.iter().position(|drawn| drawn.scrolled) else {
            return;
        };
        mark.leave();
        if mark.open > level {
            mark.go(mark.path[..=level].to_vec(), level);
            // 다음 패스가 부모를 새 활성 행으로 보고 보여 주면 사용자의 스크롤이 되돌아간다.
            mark.drawn[level].marked = true;
        }
    }

    fn moved(
        &self,
        ctx: &egui::Context,
        mark: &mut MenuMark,
        pointer: Option<egui::Pos2>,
        now: f64,
    ) {
        let top = pointer.and_then(|p| ctx.layer_id_at(p));
        let level = pointer.and_then(|p| {
            mark.drawn
                .iter()
                .rposition(|drawn| Some(drawn.layer) == top && drawn.rect.contains(p))
        });
        let Some((at, level)) = pointer.zip(level) else {
            mark.leave();
            return;
        };
        if mark.over.is_some_and(|(over, _)| over != level) {
            mark.leave();
        }
        let parent = mark.drawn[level].parent.clone();
        let list = self.list_of(&parent);
        let row = list.as_ref().and_then(|list| {
            let row = mark.drawn[level].hovered?;
            Some((row, list.row_id(row)?))
        });
        let entered = mark.over != Some((level, row.map(|(_, id)| id)));
        mark.over = Some((level, row.map(|(_, id)| id)));
        let Some((list, (row, id))) = list
            .zip(row)
            .filter(|(list, (row, _))| list.items[*row].enabled())
        else {
            // 여백·구분선·비활성 행이다. 활성 행은 그대로이고 기다리던 일만 끝난다.
            mark.wait = None;
            return;
        };
        let mut path = parent;
        path.push(id);
        let opens = list.list(&[row]).is_some();
        if mark.path.get(level) != Some(&id) {
            if mark.open > level && mark.heads_for_submenu(level, at) {
                mark.wait(now, Then::Mark(path, at));
            } else {
                self.mark_row(mark, path, at, now);
            }
            return;
        }
        if opens {
            mark.apex = Some(Apex {
                at,
                row: path.clone(),
            });
        }
        if mark.open > level {
            if mark.path.len() > level + 1 || mark.open > level + 1 {
                mark.go(path, level + 1);
            } else if matches!(&mark.wait, Some(wait) if matches!(wait.then, Then::Mark(..))) {
                mark.wait = None;
            }
        } else if opens && entered {
            mark.wait(now, Then::Open(path));
        }
    }

    /// 포인터가 `at`에 있는 행을 활성으로 만든다. 부모면 그 하위 메뉴를 열기까지 기다린다.
    fn mark_row(&self, mark: &mut MenuMark, path: Vec<egui::Id>, at: egui::Pos2, now: f64) {
        let opens = self.list_of(&path).is_some();
        let level = path.len() - 1;
        mark.go(path.clone(), level);
        if opens {
            mark.apex = Some(Apex {
                at,
                row: path.clone(),
            });
            mark.wait(now, Then::Open(path));
        }
    }

    /// 클릭한 행을 처리한다. 부모는 바로 열고, 이미 열렸으면 연 채로 둔다.
    fn clicked(&self, mark: &mut MenuMark, pointer: Option<egui::Pos2>) -> Option<Vec<usize>> {
        let (level, row) = mark
            .drawn
            .iter()
            .enumerate()
            .find_map(|(level, drawn)| Some((level, drawn.clicked?)))?;
        let mut path = mark.drawn[level].parent.clone();
        let list = self.list_of(&path)?;
        path.push(list.row_id(row)?);
        if list.list(&[row]).is_none() {
            return self.find_path(&path);
        }
        mark.apex = pointer.map(|at| Apex {
            at,
            row: path.clone(),
        });
        mark.go(path, level + 1);
        None
    }

    /// 포인터가 충분히 머물렀으면 기다리던 일을 한다. 그사이 목록이 바뀌어 그 행이 포인터 아래에 없거나 고를 수
    /// 없거나, 열려던 행에 하위 메뉴가 없어졌으면 하지 않고, 다음 이동을 새로 온 것으로 본다.
    fn rested(&self, ctx: &egui::Context, mark: &mut MenuMark, now: f64) {
        let Some(wait) = mark.wait.take_if(|wait| now >= wait.until) else {
            return;
        };
        let (Then::Open(path) | Then::Mark(path, _)) = &wait.then;
        let opens = matches!(wait.then, Then::Open(_));
        if !self.rests_on(ctx, mark, path) || opens && self.list_of(path).is_none() {
            mark.leave();
            return;
        }
        match wait.then {
            Then::Open(path) => {
                let open = path.len();
                mark.go(path, open);
            }
            Then::Mark(path, at) => self.mark_row(mark, path, at, now),
        }
    }

    /// 고를 수 있는 행 `path`가 지금 포인터 아래에 있는지.
    fn rests_on(&self, ctx: &egui::Context, mark: &MenuMark, path: &[egui::Id]) -> bool {
        let Some((id, parent)) = path.split_last() else {
            return false;
        };
        let top = mark.pointer.and_then(|p| ctx.layer_id_at(p));
        let Some(drawn) = mark.drawn.get(parent.len()) else {
            return false;
        };
        drawn.parent == parent
            && Some(drawn.layer) == top
            && drawn.under.is_some()
            && self.list_of(parent).and_then(|list| list.find(*id)) == drawn.under
    }

    /// 부모까지의 식별자 `parent`가 여는 목록. 비어 있으면 최상위 목록이다.
    fn list_of(&self, parent: &[egui::Id]) -> Option<Self> {
        self.list(&self.find_path(parent)?)
    }

    fn find_path(&self, path: &[egui::Id]) -> Option<Vec<usize>> {
        let mut at = Vec::with_capacity(path.len());
        for id in path {
            let row = self.list(&at)?.find(*id)?;
            at.push(row);
        }
        Some(at)
    }
}

impl MenuMark {
    /// 단계 `level`의 열린 부모 행을 떠난 포인터가 그 하위 상자로 가는 중인지. 떠난 자리와 하위 상자의 가까운 두
    /// 모서리가 이루는 삼각형 안이면 그렇다.
    fn heads_for_submenu(&self, level: usize, at: egui::Pos2) -> bool {
        let (Some(own), Some(sub), Some(apex)) = (
            self.drawn.get(level),
            self.drawn.get(level + 1),
            self.apex.as_ref(),
        ) else {
            return false;
        };
        self.path.get(..=level) == Some(apex.row.as_slice())
            && submenu::heads_for(at, apex.at, own.rect, sub.rect)
    }
}
