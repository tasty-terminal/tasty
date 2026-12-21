//! First-run setup state shared by the boot screen and the settings window.
mod bundle;
pub(crate) mod cli_path;
pub(crate) mod plugins_step;
pub(crate) mod probe;
mod screen;
pub(crate) mod wizard;
pub(crate) use screen::Screen;
