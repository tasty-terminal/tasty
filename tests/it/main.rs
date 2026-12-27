//! 앱 인스턴스를 공유하지 않는 본체 통합 테스트를 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.

#[path = "../spawn_diag/mod.rs"]
mod spawn_diag;

mod ci_prepare_workspace_gate;
mod cli_help_entrypoints;
mod cli_help_locales;
mod cli_maps_args_before_connecting;
mod cli_method_table_parity;
mod cli_parent_table;
mod cli_rejects_non_utf8_argv;
mod cli_remote_disconnect_notice;
mod cli_report_append_output;
mod cli_stdout_broken_pipe;
mod cli_streaming_error_data;
mod file_handler_when_fits_column;
mod hook_commands_stay_on_the_recording_path;
mod i18n_key_parity;
mod ipc_release_table_excludes_input_reproduction;
mod ipc_router_table_parity;
mod ko_particles;
mod macos_bundle_codesign;
mod method_table_readings_agree;
mod modal_state_has_one_writer;
mod native_surface_labels_i18n;
mod official_plugin_fixture_sync;
mod plugin_bump_fixup;
mod plugin_version_bump_channel;
mod run_supervisor;
mod toast_message_fits_cap;
