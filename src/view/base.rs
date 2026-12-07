pub type ViewBase = tasty_view::window::ViewBase<crate::gpu::GpuState>;

impl tasty_view::window::WindowRenderer for crate::gpu::GpuState {
    type Output = egui::FullOutput;
    fn present_ui(&mut self, window: &winit::window::Window, output: Self::Output) -> bool {
        self.finish_egui_frame(window, output)
    }
}
