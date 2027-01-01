#![forbid(unsafe_code)]

//! 본체와 갤러리가 공유하는 egui 위젯과 레이아웃.
//! Theme는 인자로 전달하고 본체의 전역 상태에는 의존하지 않는다.
//! 공용 위젯은 사용처 수와 무관하게 여기 두며 갤러리를 먼저 만드는 과정에서
//! 본체 호출자가 아직 없는 경우도 허용한다. 같은 UI를 다시 구현하지 않고 공용 함수를 사용한다.
//! 기준은 docs/architecture/ui-widgets-crate.md와 docs/dev-guide/gallery-first.md를 따른다.

pub(crate) mod accounts;
pub mod brand;
pub(crate) mod chrome;
pub(crate) mod controls;
pub(crate) mod drawing;
pub(crate) mod explorer;
pub(crate) mod html;
pub(crate) mod hub;
pub(crate) mod lists;
pub mod network;
pub(crate) mod plugins;
pub(crate) mod popups;
pub(crate) mod remote;
pub(crate) mod settings;
pub use popups::child_graph::{
    Card as ChildGraphCard, Link as ChildGraphLink, Painter as ChildGraphPainter,
    Plot as ChildGraphPlot,
};
pub mod crumb_alloc;
pub mod file_handler;
#[cfg(feature = "test-support")]
pub mod paint_order;
pub use settings::setup_wizard::{
    Action as SetupAction, Panel as SetupPanel, Pinned as SetupPinned, choice as setup_choice,
    draw as setup_wizard_panel, draw_whole as setup_wizard_panel_whole, size as setup_wizard_size,
    theme_card as setup_theme_card,
};
pub mod tokens;
pub use accounts::accounts_window::{
    AccountsPageState, AccountsWindow, AccountsWindowCopy, AccountsWindowOutput, accounts_window,
};
pub use chrome::banner::{banner_is_narrow, banner_shell, floating_banner_zone};
pub use chrome::banner_more_row::{
    BannerMoreLabel, banner_more_row, banner_more_row_height, banner_more_row_natural_width,
};
pub use chrome::banner_more_unknown::{
    BannerMoreUnknownCopy, banner_more_unknown, banner_more_unknown_height,
};
pub use chrome::chrome_slot::top_right_inset_square;
pub use chrome::empty_surface::{
    EmptySurfaceOutput, EmptySurfaceView, empty_reason_line_fit, empty_surface,
};
pub use chrome::move_source::{
    MoveRingTop, move_source_glyph_size, paint_move_source_glyph, paint_move_source_ring,
};
pub use chrome::restore_notice::{
    RestoreNoticeOutput, RestoreNoticeView, notice_column_rect, restore_notice,
};
pub use chrome::running_count::{
    paint_running_count, running_count_column, running_count_column_width, running_count_label,
    workspace_row_body_offset,
};
pub use chrome::status_bar::{
    StatusBarAction, StatusBarData, StatusBarDrawResult, StatusBarRemote, draw_status_bar_view,
};
pub use chrome::surface_focus::{
    SurfaceFocusEdge, SurfaceFocusEdgeRows, surface_bed, surface_focus_edge_rows,
};
pub use chrome::toast::{
    CardColors as ToastCardColors, FADE_IN_MS as TOAST_FADE_IN_MS,
    FADE_OUT_MS as TOAST_FADE_OUT_MS, ToastEntryView, ToastScopeView, ToastStackBottom,
    ToastViewProps, accent_color as toast_accent_color, card_colors as toast_card_colors,
    card_width_cap as toast_card_width_cap, draw_card as draw_toast_card,
    draw_single_card as draw_toast_single_card,
    draw_single_card_capped as draw_toast_single_card_capped, draw_toast_scopes,
    draw_toast_scopes_over_pages, fade_alpha as toast_fade_alpha, layout_card as toast_layout_card,
    stack_anchor as toast_stack_anchor,
};
pub use controls::autocomplete::{
    AutoComplete, AutoCompleteAction, AutoCompleteResponse, MatchMode, autocomplete_dropdown,
};
pub use controls::button::{
    Button, ButtonActivation, ButtonVariant, banner_surface, banner_surface_ctx, in_banner_surface,
    keys_are_press_only, pane_button_keys_ctx, press_only_keys_ctx,
};
pub use controls::chip::{
    BadgeVariant, KbdKey, TagVariant, badge, badge_disabled, badge_dot, badge_size,
    disabled_chip_scope, in_disabled_chip_scope, kbd, kbd_parts, kbd_parts_at, kbd_parts_width,
    kbd_text_parts_painted, kbd_width, num_keycap, num_keycap_fade, paint_badge_at,
    paint_badge_dot, paint_num_keycap, tag, tag_caps, tag_disabled, tag_mono, tag_mono_width,
    tag_truncated, tag_width, tag_with_icon,
};
pub use controls::code_area::{CodeArea, CodeAreaKeys, CodeAreaOutput};
pub use controls::control::{ControlSize, Ground};
pub use controls::field_error::{FieldErrorLine, FieldErrorState, field_error_state};
pub use controls::focus_ring::{
    control_ring_color, control_ring_gap, paint_control_ring, paint_field_ring, paint_inset_ring,
    paint_tab_inset_ring, pinned_focus, switch_ring_gap, tab_ring_inset,
};
pub use controls::help_hint::{HelpHint, HelpHintTone, RowHint};
pub use controls::icon_button::{
    IconButton, IconButtonState, IconButtonVariant, IconPainter, paint_icon_button_state,
};
pub use controls::input::Input;
pub use controls::kb_record::{KbRecordSlot, kb_record_slot, kb_record_slot_sized};
pub use controls::key_recorder::{
    KeyRecorderAction, KeyRecorderLabels, KeyRecorderState, KeyRecorderView, key_recorder,
    note_recorded_key, release_recording_lock,
};
pub use controls::language_select::{LanguageOption, LanguageSelectLabels, language_select};
pub use controls::multi_select::{
    MultiSelectAllToggle, MultiSelectLabels, multi_select, multi_select_popup_id,
    multi_select_summary, popup_chrome_width,
};
pub use controls::number_field::{number_field_note, number_field_unit, number_field_width};
pub use controls::path_field::{PathField, PathFieldOutcome, PathFieldPending};
pub use controls::plugin_avatar::{PluginAvatarSize, paint_plugin_avatar, plugin_avatar};
pub use controls::searchable_select::{
    SearchableSelect, SearchableSelectLabels, SearchableSelectOption, SearchableSelectResponse,
    SearchableSelectSpecimen, searchable_select_filter, searchable_select_popup_id,
    searchable_select_search_id,
};
pub use controls::secret_input::{SecretField, SecretInput};
pub use controls::segmented::{segment_row, segmented};
pub use controls::select::{
    SelectLook, SelectOption, select, select_by_id, select_list, select_list_width, select_on,
    select_or_placeholder, select_or_placeholder_on, select_pinned,
};
pub use controls::selectable_text::{TextWrap, selectable_label, selectable_text};
pub use controls::sequence_editor::{
    SequenceEditorAction, SequenceEditorError, SequenceEditorView, sequence_editor,
};
pub use controls::spinner::{Spinner, busy_caption, busy_caption_in_ink, busy_caption_width};
pub use controls::status_dot::{StatusKind, status_dot};
pub use controls::toggle::{
    checkbox, checkbox_mixed, checkbox_width, checkbox_with_label_color, checkbox_wrapping, switch,
    switch_on_raised, switch_with_label_color,
};
pub use controls::tooltip::{
    Tooltip, TooltipPlacement, hover_tooltip_above_end, hover_tooltip_toward, shown_tooltip_rect,
    tooltip_hover_delay_elapsed,
};
pub use drawing::attention::{
    Attention, attention_count_label, attention_edge_stroke, occupancy_edge_shows,
    occupancy_edge_stroke, surface_edge_attention, tab_title_color, workspace_attention_badges,
};
pub use drawing::dashed_edge::paint_dashed_outline;
pub use drawing::display_text::nfc as display_nfc;
pub use drawing::drop_target::{DropTintSlot, paint_drop_ring, paint_drop_tint};
pub use drawing::held_press::{
    PointerPress, hover_button_in_use, pointer_press, watch_pointer_presses,
};
pub use drawing::label_font::{
    label_font, label_font_family, label_font_family_for, set_label_language,
};
pub use drawing::spacing::{hspace, margin_all, margin_sym, vspace};
pub use explorer::explorer_columns::{
    ExplorerDetailHeads, explorer_detail_columns, explorer_detail_tail_width,
};
pub use explorer::explorer_commands::{
    ExplorerCommand, ExplorerCommandClick, ExplorerCommandLabels, ExplorerCommandsView,
    ExplorerToggle, explorer_commands, explorer_commands_compact, explorer_commands_width,
};
pub use explorer::explorer_find_bar::{
    ExplorerFindBar, ExplorerFindEvents, ExplorerFindLabels, ExplorerFindStatus, explorer_find_bar,
    explorer_find_bar_height, explorer_match_job, match_range,
};
pub use explorer::explorer_name_edit::{
    ExplorerNameEdit, ExplorerNameEvent, ExplorerNameLayout, ExplorerNameOptions,
    explorer_name_error, explorer_name_row, explorer_name_row_in,
};
pub use explorer::explorer_ops::{
    ConflictPick, ConflictProps, DragChipProps, DragOp, HostMark, OpStatusProps, OpStatusResponse,
    QueueHeader, QueueRowProps, ResultAction, ResultCardProps, ResultCardResponse, ResultLine,
    conflict_card, drag_chip, host_mark, op_queue_frame, op_queue_header, op_queue_popover,
    op_queue_rows, op_queue_width, op_status_line, result_card,
};
pub use explorer::explorer_perm_box::{
    PermBoxClick, PermBoxProps, PermBoxText, PermBoxValue, PermLayout, perm_box, perm_layout,
    perm_readout,
};
pub use explorer::explorer_select::{paint_cursor_ring, paint_marquee};
pub use explorer::file_drop_overlay::file_drop_overlay;
pub use explorer::file_handler_form::{
    FH_SUMMARY_SEP, FhCardEvents, FhCardLabels, FhFit, FhLine, FhOrigin, FhRowEvents, FhRowView,
    FhSummarySeg, FhTrailing, fh_card, fh_empty, fh_field, fh_fit_step, fh_intro, fh_line,
    fh_list_head, fh_placement, fh_row, fh_row_with_control, fh_summary_text,
};
pub use explorer::file_picker::{
    CrumbView, FilePickerAction, FilePickerEntryView, FilePickerMode, FilePickerProps, FpViewState,
    PaintedPicker, confirm_enabled as file_picker_confirm_enabled,
    draw as draw_file_picker_contents, host_badge as file_picker_host_badge,
    list_head_height as file_picker_list_head_height, row_height as file_picker_row_height,
};
pub use explorer::filter_readout::{filter_readout, filter_readout_label, filter_readout_width};
pub use explorer::folder_picker::FolderPickerFooter;
pub use html::html_address_bar::{
    HtmlAddressAction, HtmlAddressKind, HtmlAddressLabels, HtmlAddressOutput, HtmlAddressState,
    HtmlAddressView, html_address_bar, html_address_field_id, html_address_height,
    html_address_surrender_focus,
};
pub use html::html_receive_state::{HtmlReceiveKind, HtmlReceiveView, html_receive_state};
pub use html::html_remote_banner::{
    HtmlRemoteBannerOutput, HtmlRemoteBannerState, HtmlRemoteBannerView, HtmlRemoteMarkerKind,
    HtmlRemoteMarkerView, html_remote_banner, html_remote_marker, html_remote_marker_hit,
};
pub use html::html_script_banner::{
    HtmlScriptBannerOutput, HtmlScriptBannerState, HtmlScriptBannerView, HtmlScriptMarkerKind,
    html_script_banner, html_script_banner_is_narrow, html_script_marker,
};
pub use html::html_size_banner::{
    HtmlSizeAction, HtmlSizeBannerOutput, HtmlSizeBannerView, HtmlSizeDetail, html_size_banner,
};
pub use hub::hub_list::{HubListAction, HubListContent, HubListLabels, HubPager, hub_rule};
pub use lists::center_state::{
    CENTER_STATE_ERROR_GLYPH, CenterState, CenterStateOutput, CenterStateVariant,
};
pub use lists::compact_state::{CompactStateGlyph, CompactStateRow, compact_state_row};
pub use lists::drilldown::{DrillDown, DrillDownActions, DrillDownOutput, DrillDownView};
pub use lists::graph_view::{
    EdgeInk, EdgeLink, FrameVisual as GraphFrameVisual, GRAPH_NARROW_HEADER, GRAPH_POPUP_MINIMUM,
    GraphCanvasProps, GraphChromeAction, GraphChromeLabels, GraphData, GraphDrawerSplit,
    GraphEdgeData, GraphFrame, GraphMinimap, GraphNavigation, GraphNodeData, GraphNodeKind,
    GraphPainter, GraphView, JobFrameView, Lod as GraphLod, NodeVisual as GraphNodeVisual,
    Transform as GraphTransform, WaitAnswer, WaitBlock, WaitDraft, WaitEvent, WaitNotice,
    WaitPreview, WaitResponse, WorkflowCardView, WorkflowStatus,
    ZOOM_FIT_MAX as GRAPH_ZOOM_FIT_MAX, ZOOM_MAX as GRAPH_ZOOM_MAX, ZOOM_MIN as GRAPH_ZOOM_MIN,
    ZOOM_STEP as GRAPH_ZOOM_STEP, draw_graph_canvas, draw_zoom_cluster, drawer_body,
    drawer_heading, drawer_log_block, drawer_mono_row, drawer_output_cut, drawer_prose_block,
    drawer_row, drawer_section, drawer_text_block, drop_size, ellipsize as graph_ellipsize,
    frame_header_rect as graph_frame_header_rect, graph_with_drawer, machine_scoped_id,
    orientation_key as graph_orientation_key, orthogonalize as graph_orthogonalize,
    paint_arrow as graph_paint_arrow, paint_drawer_divider,
    paint_edge_line as graph_paint_edge_line, paint_graph_minimap, paint_job_frame,
    paint_lod_chip as graph_paint_lod_chip, paint_selection_ring as graph_paint_selection_ring,
    paint_workflow_card, round_corners as graph_round_corners, run_layout_config,
    shape_key as graph_shape_key, text_width as graph_text_width, workflow_card_colors,
    workflow_kind_icon, workflow_status_border, workflow_status_colors,
    zoom_cluster_rect as graph_zoom_cluster_rect, zoom_cluster_size as graph_zoom_cluster_size,
};
pub use lists::horizontal_tab_bar::{
    TabScrollArrowInk, TabScrollArrowSide, horizontal_tab_bar_with_arrows, paint_tab_scroll_arrow,
};
pub use lists::listctrl::{
    ListCtrl, ListCtrlFocusRing, ListCtrlItem, ListCtrlOutput, ListCtrlTrailing,
};
pub use lists::menu_body::{
    MenuBody, MenuBodyItem, MenuBodyRow, MenuIconPainter, MenuMark, MenuPress, MenuRoom, MenuStep,
    paint_menu_box,
};
pub use lists::menu_item::{
    MenuItemVariant, menu_item, menu_item_kbd, menu_item_kbd_with_hover, menu_item_with_hover,
    menu_label_galley, menu_option, menu_option_icon, menu_option_value, menu_separator,
};
pub use lists::resize_grip::{modhint_resize_grip, resize_grip_segments};
pub use lists::row_ink::{RowParent, RowState};
pub use lists::state_screen::{GlyphPainter, StateGlyph, StateScreenView, state_screen};
pub use lists::tab_content_frame::{settings_content_column, tab_content_frame};
pub use lists::table::{
    Table, TableAlign, TableColumn, TableColumnWidth, TableOutput, TableSortDir, fixed_total_width,
    in_hovered_table_row, in_selected_table_row, table_cell_ink,
};
pub use plugins::auth_status::{
    PluginStatus, StatusTone, plugin_needs_confirm, plugin_status, plugin_status_height,
};
pub use plugins::clipboard_viewer::{
    SEG_COMPACT_AT, SegmentIconPainter, TypeSegment, draw_type_segments, seg_shows_label,
};
pub use plugins::hub_plugins::{
    HubPluginJob, HubPluginRow, HubPluginUninstall, HubPluginsAction, HubPluginsLabels,
    HubPluginsView, PluginUpdateCheckView, VersionWarningClick, VersionWarningView, hub_plugins,
    plugin_update_check, plugin_update_check_height, version_warning, version_warning_height,
};
pub use plugins::plugin_add::{
    PluginAddBarClicks, PluginAddBarView, PluginAddPickerOutput, PluginAddPickerView,
    PluginFingerprintLineView, PluginManifestCardOutput, PluginManifestCardView, PluginTrustKind,
    label_header as plugin_label_header, plugin_add_bar, plugin_add_empty_hint,
    plugin_add_path_picker, plugin_add_read_error, plugin_fingerprint_line, plugin_manifest_card,
    plugin_reserved_id_banner, plugin_signature_invalid_detail, plugin_trust_box,
    short_fingerprint,
};
pub use plugins::plugin_banner_body::{
    PLUGIN_BANNER_BODY_MAX_ROWS, PluginBannerBodyCut, plugin_banner_body,
    plugin_banner_body_host_tooltip, plugin_banner_body_line_height,
    show_plugin_banner_body_tooltip, take_plugin_banner_body_cut,
};
pub use plugins::plugin_detail::{
    PluginAttentionBarAction, PluginAttentionBarView, PluginAttentionRowView,
    PluginDetailBarClicks, PluginDetailBarUpdate, PluginDetailBarView, PluginIdentityView,
    PluginKeycap, PluginKeycapAltStyle, PluginKeycapStyle, PluginKeycapWordStyle, PluginMetaView,
    PluginRecoveryBar, PluginRecoveryClick, PluginUninstallConfirmClicks,
    PluginUninstallConfirmView, homepage_display, is_web_homepage, paint_plugin_attention_row,
    plugin_attention_bar, plugin_command_row, plugin_detail_bar, plugin_detail_bar_frame,
    plugin_detail_bar_height, plugin_detail_bar_view_height, plugin_detail_desc_hidden,
    plugin_detail_description, plugin_detail_identity, plugin_detail_meta, plugin_detail_name_row,
    plugin_keycap_parts, plugin_keycaps, plugin_uninstall_confirm_bar,
    plugin_uninstall_confirm_bar_height, plugin_version_warning_bar,
    plugin_version_warning_bar_height,
};
pub use plugins::plugin_paths::{
    PluginInstallPathsView, plugin_detail_section, plugin_detail_section_gap, plugin_folder_path,
    plugin_install_paths,
};
pub use plugins::plugins_header::{
    PluginsHeader, PluginsHeaderFilter, PluginsHeaderOutput, PluginsHeaderTab, plugins_header,
    plugins_segment_tab,
};
pub use popups::approval_choice::approval_choice;
pub use popups::capture_region::CaptureInks;
pub use popups::capture_tile::{capture_tile_size, paint_capture_tile};
pub use popups::collapsed_popup::{
    CollapseButton, CollapseButtonOutput, CollapsedForm, CollapsedLook, CollapsedPlacement,
    ExpandedPlacement, collapsed_frame_sizes, fits_bounds, paint_collapsed_popup, place_collapsed,
    place_collapsed_at, place_expanded, popup_collapse_button, scope_inset,
};
pub use popups::display_windows::{Choice as DisplayChoice, DisplayRow, picker as display_picker};
pub use popups::info_modal::{
    InfoModalButton, InfoModalOutput, InfoModalParagraph, InfoModalParagraphKind, InfoModalSpan,
    InfoModalSpanKind, InfoModalStyle, InfoModalView, footer_height as info_modal_footer_height,
    info_modal, parse_emphasis as info_modal_parse, shell_height as info_modal_shell_height,
};
pub use popups::popup_focus_border::PopupFocusBorder;
pub use popups::popup_title::{
    elide_popup_title, paint_popup_title_glyph, popup_title_font, popup_title_text_rect,
    show_popup_title_tooltip,
};
pub use popups::ports_favorites::{
    FavoriteFocus, FavoriteNote, FavoriteResponse, FavoriteStatus, PortFavoriteRow, PortsFavorites,
};
pub use popups::ports_header::{PortsHeader, PortsHeaderButton};
pub use popups::ports_table::{
    ElidedLabel, PortsColumn, ports_process_cell, ports_star_column_width, ports_table,
};
pub use popups::ports_tabs::PortsTabs;
pub use popups::rename_popup::{
    RenamePopupAction, RenamePopupLayout, RenamePopupView, rename_pad_x, rename_popup,
    rename_popup_base_height,
};
pub use popups::script_confirm::{
    SCRIPT_CONFIRM_PAD_X, ScriptConfirmOutput, ScriptConfirmView, script_confirm,
};
pub use popups::workflow_empty::{
    WORKFLOW_EMPTY_ICON_SIZE, WorkflowEmptyView, paint_workflow_empty,
};
pub use popups::workflow_notices::workflow_notices;
pub use popups::workflow_questions::{WorkflowQuestion, workflow_questions};
pub use remote::attach_loading::{LoadingPlacement, PendingIndicator, paint_loading_overlay};
pub use remote::attach_refusal::{
    attach_refusal_mark, attach_refusal_mark_size, paint_attach_refusal_mark,
};
pub use remote::attach_size_sync::{
    AttachSizeSyncBannerClicks, AttachSizeSyncBannerView, attach_size_sync_banner,
    attach_size_sync_banner_content,
};
pub use remote::close_remote_confirm::{
    CloseRemoteConfirmOutput, CloseRemoteConfirmView, close_remote_confirm,
};
pub use remote::remote_mark::{
    LinkRemoteTip, RemoteMark, fh_remote_mark_width, fh_remote_path_budget,
    fh_remote_path_budget_from, fh_remote_word_width, link_tip_rect, paint_fh_remote_mark,
};
pub use remote::remote_row_menu::{
    REMOTE_ROW_CLOSE_LOCAL_KEY, REMOTE_ROW_CLOSE_REMOTE_KEY, REMOTE_ROW_CONNECT_KEY,
    REMOTE_ROW_DISCONNECT_KEY, REMOTE_ROW_RECONNECT_KEY, RemoteRowMenu, RemoteRowState,
    remote_row_menu,
};
pub use remote::remote_row_popup::{
    REMOTE_ROW_POPUP_WIDTH, REMOTE_ROW_USER_BODY_STAY, RemoteRowPopupBody, RemoteRowPopupCopy,
    RemoteRowPopupKind, RemoteRowPopupView, RemoteRowReason, remote_row_line, remote_row_popup,
    remote_row_popup_copy, remote_row_state_word_key, remote_row_tag_line,
};
pub use remote::remote_tool::{
    LocalSshHost, LocalSshSectionData, ProtocolFilterItem, ProtocolFilterLabels, RemoteRowChip,
    TabStripData, draw_local_ssh_section, draw_protocol_filter_body, draw_protocol_filter_button,
    draw_tab_strip, draw_tab_strip_with_focus_look, filter_dropdown_content_width, ghost_button,
    primary_button, remote_list_row, remote_row_actions_width, remote_row_title, secondary_button,
    warn_badge, warn_badge_width,
};
pub use settings::boot_error::{BootErrorView, boot_error_screen};
pub use settings::hub_themes::{
    HubThemeFailure, HubThemeRow, HubThemesAction, HubThemesLabels, HubThemesView, hub_themes,
};
pub use settings::kb_plugins::{
    KB_PLUGIN_MODE_CUSTOM, KB_PLUGIN_MODE_INHERIT, KB_PLUGIN_MODE_NONE, KbPluginKeyProblem,
    KbPluginLabels, KbPluginRowOutput, KbPluginRowRects, KbPluginRowView, KbPluginSlot,
    KbPluginsOutput, KbPluginsView, kb_plugins_subtab,
};
pub use settings::mac_permissions::{
    MacPermissionsOutput, MacPermissionsView, PermRow, PermState, mac_permissions,
};
pub use settings::override_row::{
    OverrideCell, OverrideLayout, override_row, override_row_fits, override_row_layout,
    override_row_with_error,
};
pub use settings::script_trigger::{
    script_trigger_add_control, script_trigger_menu, script_trigger_menu_frame,
};
pub use settings::settings_budget::{
    BudgetFieldCopy, BudgetFieldRead, BudgetMeasured, budget_field, budget_measured_line,
};
pub use settings::settings_display::{
    DISPLAY_CARD_HEIGHT, DISPLAY_CARD_WIDTH, DisplayCopy, ScaleChoice, display_scale_card,
    display_section,
};
pub use settings::settings_frame_rate::{FpsField, FrameRateCopy, frame_rate_section};
pub use settings::settings_hub::{
    HubAccountView, HubAction, HubBody, HubConflict, HubDeviceCheck, HubDeviceView, HubFocus,
    HubForget, HubHeldKey, HubItems, HubKeyForm, HubKeyPress, HubKeyView, HubLoss, HubMoved,
    HubNotSaved, HubNoticeId, HubPageDrawn, HubPageView, HubPassphraseForm, HubPassphraseKind,
    HubPassphraseStep, HubPassphraseView, HubPopup, HubPopupPress, HubPopupStep, HubReason,
    HubRecordProblem, HubRecordUnsaved, HubRecoverForm, HubRecoverStep, HubResult, HubResultKind,
    HubResultSlot, HubSaveForm, HubSaveMode, HubSaveMoved, HubSaveNotice, HubSavePress,
    HubSaveStep, HubSaveView, HubSharing, HubSignIn, HubSignInEnd, HubSlot, HubSlotDiff,
    HubSlotList, HubSlotSaved, HubSlotState, HubSlots, HubStartOverForm, HubStartOverStep,
    HubStartOverView, HubUnsureAsk, HubUnsurePress, HubUnsureSignIn, HubUnsureView,
    hub_clear_not_sent, hub_page, hub_page_left, hub_passphrase, hub_passphrase_height, hub_popup,
    hub_popup_closed_by_key, hub_popup_height, hub_popup_scrolled, hub_recover, hub_recover_height,
    hub_recovery_key, hub_recovery_key_height, hub_save, hub_start_over, hub_start_over_height,
    hub_unsure, hub_unsure_height,
};
pub use settings::settings_relation::{
    SaveBlockedNotice, elided_line, paint_relation_mark, relation_l2_title_width,
    relation_mark_width, save_blocked_notice, save_blocked_notice_height,
};
pub use settings::settings_row::{
    RowLine, RowLineTone, SettingsRow, settings_info_note, settings_label_cell,
    settings_label_column, settings_label_gap, settings_row_caption,
};
pub use settings::settings_row_stack::{StackRow, row_should_stack, settings_stack_row};
pub use settings::settings_share::{
    SHARE_GROUPS, ShareCopy, ShareDirection, ShareExportAction, ShareExportCause, ShareExportPhase,
    ShareExportView, ShareFileError, ShareFileErrorView, ShareHomeAction, ShareHomeDrawn,
    ShareHomeView, ShareImportAction, ShareImportCause, ShareImportKind, ShareImportPhase,
    ShareImportRow, ShareImportView, ShareNotice, SharePage, SharePluginValues, ShareReady,
    ShareSource, ShareTheme, ShareThemeFolder, ShareTone, ShareUnreadable, ShareUnsaved,
    ShareUnsavedFor, ShareUnsavedPhase, ShareWait, share_export, share_file_error, share_home,
    share_import, share_section_rank, share_sections, share_shortcuts_entry, share_unsaved,
    share_unsaved_height,
};
pub use settings::setup_wizard_plugins::{
    SetupGetAll, SetupNotInstalled, SetupPluginMark, SetupPluginRow, SetupPluginsAction,
    SetupPluginsAll, SetupPluginsContent, SetupPluginsView, SetupSummary, SetupSummaryRow,
    setup_plugins, setup_summary,
};
pub use settings::shell_setup::{
    SHELL_SETUP_FORM_WIDTH, ShellSetupCheck, ShellSetupOutput, ShellSetupView,
    git_bash_display_path, shell_setup_screen,
};
/// egui-mesh 플러그인의 문맥도 본체와 같은 egui 기본값을 쓴다.
pub use tasty_egui_theme::keep_defaults as keep_egui_defaults;

pub use chrome::bar_reopen::{
    BarReopenEdge, BarReopenState, bar_reopen_button, bar_reopen_rect, bar_reopen_status_lead,
    paint_bar_reopen,
};
pub use controls::warning_callout::warning_callout;
pub use drawing::ui_code::{
    UiCodeContainer, UiCodeTokens, UiCopySpan, center_ui_copy_rows, paint_ui_copy, split_ui_copy,
    ui_code_font, ui_code_rects, ui_copy, ui_copy_in, ui_copy_job, ui_copy_size,
};
pub use html::webview_page_tile::{
    DisplayNotice, WebviewPageState, WebviewPageTileOutput, webview_page_min_height,
    webview_page_tile,
};
pub use lists::tree_row::{
    italicize_name, tree_row, tree_row_cut, tree_row_icon_center, tree_row_matching,
    tree_row_with_tail, tree_row_with_tail_fg,
};
pub use lists::two_depth::{two_depth_layout, two_depth_layout_filtered};
pub use lists::workflow_row_summary::{
    WorkflowRowNeeds, WorkflowRowSummaryView, draw_workflow_row_summary,
};

pub use chrome::notifications::{
    NotificationAction, NotificationJump, NotificationLabels, NotificationPanelState,
    NotificationRow, NotificationSummary, NotificationTone, notification_item_expanded,
    notification_panel, notification_summary, notification_summary_across,
    notification_summary_across_width, notification_summary_block_height,
    notification_summary_toward,
};

pub use settings::settings_anomaly::{AnomalySection, settings_anomaly};
pub use settings::sub_event_row::{SubEventKey, SubEventRowAction, SubEventRowView, sub_event_row};

pub use popups::graph_base_picker::{GraphPickerLabels, GraphPickerRow, graph_base_picker};
