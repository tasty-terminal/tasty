//! surface 실행 객체의 등록·캡처·복원·정리.

pub(crate) mod egui_mesh_surface;
#[cfg(feature = "gui")]
pub(crate) mod html_receive;
#[cfg(feature = "gui")]
pub(crate) mod html_script;
#[cfg(feature = "gui")]
pub(crate) mod input_target_changes;
pub(crate) mod kind_catalog;
pub(crate) mod restored_presentation;
#[cfg(feature = "gui")]
pub(crate) mod surface_binding;
pub(crate) mod surface_capture;
pub(crate) mod surface_cleanup;
pub(crate) mod surface_objects;
pub(crate) mod surface_registry;
pub(crate) mod surface_restorer;
#[cfg(feature = "gui")]
pub(crate) mod surface_sizes;
