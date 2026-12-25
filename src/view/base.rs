pub type ViewBase = tasty_view::window::ViewBase<crate::gpu::GpuState>;

impl tasty_view::window::WindowRenderer for crate::gpu::GpuState {
    type Output = egui::FullOutput;
    fn present_ui(
        &mut self,
        window: &winit::window::Window,
        output: Self::Output,
    ) -> tasty_view::window::UiPresent {
        self.finish_egui_frame(window, output)
    }
    fn surface_recovery(&self) -> &tasty_view::surface_recovery::SurfaceRecovery {
        &self.surface_recovery
    }
    fn surface_recovery_mut(&mut self) -> &mut tasty_view::surface_recovery::SurfaceRecovery {
        &mut self.surface_recovery
    }
    fn note_device_loss(&mut self, now: std::time::Instant) {
        self.note_device_loss(now);
    }
    fn collect_acquire(&mut self) -> bool {
        self.collect_acquire()
    }
}
