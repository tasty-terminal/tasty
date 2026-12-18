//! Move client-side state without closing the transport or replacing the row identity.
use super::ClientState;
impl ClientState {
    pub(crate) fn move_row(&mut self, to: &mut Self, row: u32, surfaces: &[u32]) {
        macro_rules! maps{
            ($id:expr,$($key:ident),*)=>{$(if let Some(value)=self.$key.remove(&$id){to.$key.insert($id,value);})*}
        }
        macro_rules! sets{
            ($id:expr,$($key:ident),*)=>{$(if self.$key.remove(&$id){to.$key.insert($id);})*}
        }
        maps!(
            row,
            row_tokens,
            row_states,
            row_views,
            mirror_capture_pastes,
            mirror_workspace_ids,
            mirror_locations
        );
        to.pending_image_uploads.extend(
            self.pending_image_uploads
                .extract_if(.., |q| q.mirror_ws_id == row),
        );
        to.pending_list_dir_forward.extend(
            self.pending_list_dir_forward
                .extract_if(.., |q| q.local_ws_id == row),
        );
        to.pending_git_query_forward.extend(
            self.pending_git_query_forward
                .extract_if(.., |q| surfaces.contains(&q.local_surface_id)),
        );
        to.pending_markdown_content_forward.extend(
            self.pending_markdown_content_forward
                .extract_if(.., |q| surfaces.contains(&q.local_surface_id)),
        );
        for &id in surfaces {
            maps!(
                id,
                pending_resize_forward,
                explorer_hosts,
                pending_mesh_context_forward,
                pending_mesh_input_forward,
                mirror_surface_cwd
            );
            sets!(
                id,
                pending_attention_clear_forward,
                explorer_writable,
                pending_mesh_full_resend_forward,
                mirror_busy_surfaces
            );
            self.attach_mesh_frames
                .transfer_to(&mut to.attach_mesh_frames, id);
            self.explorer_sources
                .transfer_to(&mut to.explorer_sources, id);
            self.mirror_foreground
                .transfer_to(&mut to.mirror_foreground, id);
        }
    }
}
#[test]
fn a_saved_row_keeps_its_token_and_only_its_surfaces() {
    let mut a = super::RemoteState::new().client;
    let mut b = super::RemoteState::new().client;
    let token = std::sync::Arc::new(());
    a.row_tokens.insert(13, token.clone());
    a.mirror_busy_surfaces.extend([8, 9]);
    a.move_row(&mut b, 13, &[9]);
    assert!(!a.row_tokens.contains_key(&13));
    assert!(std::sync::Arc::ptr_eq(&token, &b.row_tokens[&13]));
    assert_eq!(a.mirror_busy_surfaces, [8].into());
    assert_eq!(b.mirror_busy_surfaces, [9].into());
}
