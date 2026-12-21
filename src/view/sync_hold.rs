impl crate::view::main::MainView {
    /// 보이지 않거나 없어진 surface의 블록 기록을 지운다. 보류 마감을 처리하기 전에 불러,
    /// 숨은 surface의 마감이 이 창에 dirty와 redraw를 만들지 않게 한다. 그 surface는 다시 보일 때
    /// 전환 프레임이 그리고, 그 뒤 블록 출력은 처음부터 다시 보류한다.
    pub(crate) fn forget_hidden_sync_holds(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) {
        if self.base.state.sync_hold.is_empty() {
            return;
        }
        let mut hold = std::mem::take(&mut self.base.state.sync_hold);
        hold.retain_surfaces(|sid| self.is_surface_visible(engine, sid));
        self.base.state.sync_hold = hold;
    }
}
