//! plugin 팝업 하나의 egui 레이어를 아래에서 위 순서로 모은다. 덮는 팝업은 덮음 막이 Area와 셸 두 레이어다.

use egui::{Context, Id, LayerId, Order, Rect};

use crate::adapters::ui::popup::key_input::focus::WindowCover;

/// plugin 팝업 인스턴스의 셸 레이어.
pub(super) fn shell_layer(instance_id: u64) -> LayerId {
    LayerId::new(
        Order::Foreground,
        Id::unique("plugin_mesh_popup").with(instance_id),
    )
}

/// 셸의 덮음 막이 레이어. 셸 바로 아래에 둔다.
fn block_layer(shell: LayerId) -> LayerId {
    LayerId::new(
        shell.order,
        shell
            .id
            .with(crate::adapters::ui::popup::key_input::focus::COVER_BLOCK),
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

/// Register this instance's pointer barrier before its shell at the same stack position.
pub(super) fn push_popup_layers(
    ctx: &Context,
    layers: &mut Vec<(u64, LayerId)>,
    z: u64,
    shell: LayerId,
    cover: Option<Rect>,
) -> Option<LayerId> {
    let block = cover.map(|scope| {
        crate::adapters::ui::popup::key_input::press::block_pointer(
            ctx,
            block_layer(shell).id,
            scope,
        )
    });
    if let Some(layer) = block {
        layers.push((z, layer));
    }
    layers.push((z, shell));
    block
}

#[cfg(test)]
#[path = "tests/cover_layers_tests.rs"]
mod tests;
