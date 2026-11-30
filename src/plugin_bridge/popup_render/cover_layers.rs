//! plugin 팝업 하나의 egui 레이어를 아래에서 위 순서로 모은다. 덮는 팝업은 덮음 막이 Area와 셸 두 레이어다.

use egui::{Context, Id, LayerId, Order, Rect};

use crate::adapters::ui::popup::focus::WindowCover;

/// plugin 팝업 인스턴스의 셸 레이어.
pub(super) fn shell_layer(instance_id: u64) -> LayerId {
    LayerId::new(
        Order::Foreground,
        Id::new("plugin_mesh_popup").with(instance_id),
    )
}

/// 셸의 덮음 막이 레이어. 셸 바로 아래에 둔다.
fn block_layer(shell: LayerId) -> LayerId {
    LayerId::new(
        shell.order,
        shell
            .id
            .with(crate::adapters::ui::popup::focus::COVER_BLOCK),
    )
}

/// 창을 덮는 plugin 팝업 인스턴스의 창 하한 경계. 막이와 본체(셸)다. 하한은 막이이고, 패스 시작이 셸을 막이 바로
/// 위로 옮긴다. 덮개가 빠질 때 포커스를 놓을 레이어는 셸이다.
pub(crate) fn window_cover(instance_id: u64, z_seq: u64) -> WindowCover {
    let shell = shell_layer(instance_id);
    WindowCover {
        block: block_layer(shell),
        body: shell,
        owner: None,
        z: z_seq,
    }
}

/// 이번 패스에 plugin 레이어를 올려야 하는지 모은다. 누름이 든 패스와 막이가 다시 보인 패스는 모두 함께 올리고
/// (`all`), 막이가 자기 셸 위에 있는 패스는 그 셸 자리부터 뒤만 올린다(`fix`).
#[derive(Default)]
pub(super) struct PassLift {
    all: bool,
    /// 셸 위에서 찾은 막이와 그 셸. 한 패스에 하나만 바로잡고, 나머지는 다음 패스에 찾는다.
    fix: Option<(LayerId, LayerId)>,
}

impl PassLift {
    /// 이번 패스에 plugin 레이어를 모두 올리게 한다.
    pub(super) fn request(&mut self) {
        self.all = true;
    }

    /// 셸(`shell`) 위에 있는 막이(`block`)를 셸 바로 아래로 되돌리게 한다. 이미 하나를 맡았으면 그대로 둔다.
    fn keep_below(&mut self, shell: LayerId, block: LayerId) {
        self.fix.get_or_insert((shell, block));
    }

    /// 이번 패스의 plugin 레이어(`layers`, 아래에서 위 순서)를 올린다. egui는 함께 올린 레이어끼리 기존 순서를
    /// 지키고 올리지 않은 레이어를 그 아래에 둔다. 순서에 없던 레이어는 이 순서대로 끝에 붙인다.
    ///
    /// `all`이면 모두 올린다. 바로잡을 막이가 있어도 함께 올려 막이가 셸 위에 남고, 되돌림은 `all`이 아닌 다음
    /// 패스로 미뤄진다. 막이를 빼고 모두 올리면 막이가 plugin 레이어 맨 아래로 가, 셸이 맨 아래가 아닐 때 다른
    /// 팝업의 셸 아래에 남는다.
    ///
    /// `all`이 아니고 바로잡을 막이가 있으면, 이번 패스까지 쌓인 순서 벡터(`Memory::layer_ids`)에서 그 셸 자리부터
    /// 뒤에 있는 레이어(순서에 아직 없는 레이어 포함) 가운데 그 막이를 뺀 것만 올린다. 셸 앞 레이어와 막이는
    /// 제자리라 막이가 셸 바로 아래로 오고, 다른 팝업끼리의 순서는 그대로다.
    pub(super) fn apply(&self, ctx: &Context, layers: &[LayerId]) {
        if self.all {
            for layer in layers {
                ctx.move_to_top(*layer);
            }
        } else if let Some((shell, block)) = self.fix {
            let lifted: Vec<LayerId> = ctx.memory(|m| {
                let at = |layer: LayerId| m.layer_ids().position(|l| l == layer);
                let from = at(shell);
                layers
                    .iter()
                    .copied()
                    .filter(|l| *l != block && at(*l).is_none_or(|p| Some(p) >= from))
                    .collect()
            });
            for layer in lifted {
                ctx.move_to_top(layer);
            }
        }
    }
}

/// 이번 패스에 그릴 plugin 팝업 하나의 레이어를 `layers`에 넣는다. 덮는 팝업(`cover`가 덮는 범위)은 덮음 막이
/// Area를 먼저 등록해 그 범위의 아래 위젯 입력을 막고, 셸(`shell`)을 그 뒤에 넣는다. 등록한 막이 레이어를 돌려준다.
///
/// 막이는 Area라 직전 패스에 보이지 않았으면 egui가 혼자 맨 위로 올린다. 셸은 Area 없이 칠하는 레이어라 함께
/// 오르지 않아, 숨었다가 다시 보인 패스(워크스페이스를 오갈 때)에 막이가 셸 위로 간다. 그 패스에는 `lift`로
/// 이번 패스 plugin 레이어를 모두 함께 올린다. 셸만 올리면 다시 보인 팝업이 나중에 연 다른 plugin 팝업 위로 간다.
/// 다시 보인 막이가 이미 셸 위에 있으면 함께 올려도 셸 위에 남으므로 아래 되돌림만 건다. 그 패스에는 egui가
/// 다시 보인 막이를 올려 되돌리지 못하고 다음 패스에 되돌린다.
/// 셸이 아직 순서에 없으면(처음 보인 패스) 막이 바로 뒤에 바로 등록한다. 패스 끝 올림까지 미루면 그 사이에
/// 위 팝업의 막이 Area가 먼저 등록돼, 이 셸이 위 팝업의 막이보다 위에 든다.
///
/// 셸이 막이보다 먼저 순서에 든 경우(접힌 팝업은 셸 id로 보기 버튼 Area를 띄우므로, 덮지 않고 접혀 있던 팝업을
/// 펼쳐 덮게 되면 막이가 셸 뒤에 등록된다)에는 함께 올려도 막이가 셸 위에 남는다. 이번 패스까지 쌓인 순서 벡터
/// (`Memory::layer_ids`)에서 막이가 셸 뒤에 있으면 `lift`가 셸 자리부터 뒤의 레이어를 막이만 빼고 올려 막이를
/// 셸 바로 아래로 되돌린다(`PassLift::apply`). 펼친 팝업이 아래든 위든 다른 팝업과의 순서는 그대로다.
/// 펼침에서 막이가 셸 위에 있는 패스는 펼친 패스 1개다. 막이가 처음 보인 그 패스에는 egui가 막이 Area를 스스로
/// 올려 되돌리지 못하고 다음 패스에 되돌린다. 그 다음 패스에 누름이나 다른 막이의 다시 보임이 겹치면 모두 함께
/// 올리므로 되돌림이 그런 일이 없는 패스까지 미뤄진다. 뒤로·앞으로 버튼 누름은 누름으로 보지 않아 함께 올리지
/// 않는데 egui는 눌린 막이 Area를 올리므로, 그 패스에는 그 막이만 셸 위로 가고 다음 조용한 패스에 되돌린다.
/// 한 패스에 막이 하나만 되돌리므로 셸 위의 막이가 n개면 조용한 패스 n개가 걸린다.
pub(super) fn push_popup_layers(
    ctx: &Context,
    layers: &mut Vec<LayerId>,
    lift: &mut PassLift,
    shell: LayerId,
    cover: Option<Rect>,
) -> Option<LayerId> {
    let block = cover.map(|scope| {
        let block = block_layer(shell);
        let block_id = block.id;
        let (reappears, above_shell) = ctx.memory(|m| {
            let at = |layer: LayerId| m.layer_ids().position(|l| l == layer);
            let above_shell = at(block).zip(at(shell)).is_some_and(|(b, s)| b > s);
            (!m.areas().visible_last_frame(&block), above_shell)
        });
        if above_shell {
            lift.keep_below(shell, block);
        } else if reappears {
            lift.request();
        }
        layers.push(crate::adapters::ui::popup::press::block_pointer(
            ctx, block_id, scope,
        ));
        if !ctx.memory(|m| m.layer_ids().any(|l| l == shell)) {
            ctx.move_to_top(shell);
        }
        block
    });
    layers.push(shell);
    block
}

#[cfg(test)]
#[path = "cover_layers_tests.rs"]
mod tests;
