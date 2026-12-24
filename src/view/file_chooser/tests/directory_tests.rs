use super::*;
use crate::ports::directory::{DirectoryReader, DirectoryRequest};

#[test]
fn a_new_folder_retries_admission_and_discards_the_previous_reply() {
    #[derive(Default)]
    struct Reader {
        full: bool,
        request: Option<DirectoryRequest>,
    }
    impl DirectoryReader for Reader {
        fn submit_directory(&mut self, request: DirectoryRequest) -> Result<(), DirectoryRequest> {
            if self.full {
                return Err(request);
            }
            assert!(self.request.replace(request).is_none());
            Ok(())
        }
    }

    let mut chooser = LocalFileChooser::default();
    chooser.begin_at("test", FileChooserMode::Open, Vec::new(), "a".into());
    let mut reader = Reader::default();
    assert!(!chooser.poll_directory_reads(&mut reader));
    let first = reader.request.take().unwrap();
    assert_eq!(first.path, Path::new("a"));

    chooser.session.as_mut().unwrap().navigate("b".into());
    assert!(first.reply.send(Ok(Default::default())).is_err());
    reader.full = true;
    assert!(!chooser.poll_directory_reads(&mut reader));
    assert!(reader.request.is_none());
    reader.full = false;
    assert!(!chooser.poll_directory_reads(&mut reader));
    let next = reader.request.take().unwrap();
    assert_eq!(next.path, Path::new("b"));
    let entry = DirEntryInfo {
        name: "only-b".into(),
        ..Default::default()
    };
    assert!(
        next.reply
            .send(Ok(crate::core::fs_list::FolderListing {
                entries: vec![entry],
                folds_case: false
            }))
            .is_ok()
    );
    assert!(chooser.poll_directory_reads(&mut reader));
    assert!(!chooser.poll_directory_reads(&mut reader));
    let session = chooser.session.as_ref().unwrap();
    assert_eq!(session.entries.len(), 1);
    assert_eq!(session.entries[0].name, "only-b");
    assert!(matches!(session.load, FpViewState::Loaded));
}
