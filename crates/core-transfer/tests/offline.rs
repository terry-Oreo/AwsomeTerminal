#[path = "../../core-proto/tests/common/offline_session.rs"]
mod offline_session;

use core_model::*;
use core_proto::NonInteractiveHandler;
use core_transfer::*;
use offline_session::Fake;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn manager() -> TransferManager {
    TransferManager::new(1, None, Arc::new(NonInteractiveHandler::strict()))
}

#[tokio::test]
async fn relative_roots_preserve_matching_files_and_unrelated_entries_abort() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("report"), b"abcdef").unwrap();
    let opts = SyncOptions {
        direction: SyncDirection::Download,
        compare: SyncCompareMode::SizeOnly,
        delete_extra: true,
        dry_run: true,
    };
    for root in [".", "/", "prefix", "/prefix"] {
        let plan = plan_sync(&Fake, dir.path(), &RemotePath::new(root), &opts)
            .await
            .unwrap();
        assert_eq!(plan.actions, [SyncAction::Skip("report".into())]);
    }
    assert!(
        plan_sync(&Fake, dir.path(), &RemotePath::new("wrong"), &opts)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn resume_validates_whole_prefix_and_restores_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("report");
    let opts = TransferOptions {
        conflict_policy: ConflictPolicy::Resume,
        ..Default::default()
    };
    for prefix in [b"abc", b"XYZ", b"a\0c"] {
        std::fs::write(part_file_path(&p), prefix).unwrap();
        manager()
            .download_file(
                &Fake,
                &RemotePath::new("/report"),
                &p,
                &opts,
                None,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abcdef");
    }
    for direction in [SyncDirection::Download, SyncDirection::Mirror] {
        let opts = SyncOptions {
            direction,
            ..Default::default()
        };
        let plan = plan_sync(&Fake, dir.path(), &RemotePath::root(), &opts)
            .await
            .unwrap();
        assert_eq!(plan.actions, [SyncAction::Skip("report".into())]);
    }
}

#[tokio::test]
async fn checksum_errors_are_terminal_and_do_not_replace_destination() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("report");
    std::fs::write(&p, b"original").unwrap();
    let opts = TransferOptions {
        verify_checksum: Some(ChecksumAlgo::Sha256),
        preserve_permissions: false,
        preserve_timestamps: false,
        ..Default::default()
    };
    let journal = Arc::new(core_store::AppStore::open_in_memory().unwrap());
    let mgr = TransferManager::new(
        1,
        Some(journal.clone()),
        Arc::new(NonInteractiveHandler::strict()),
    );
    let remote = RemotePath::new("/report");
    assert!(
        mgr.download_file(&Fake, &remote, &p, &opts, None, CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"original");
    assert!(
        mgr.upload_file(&Fake, &p, &remote, &opts, None, CancellationToken::new())
            .await
            .is_err()
    );
    let rows = journal.list_transfers(false).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| r.state == TransferState::Failed && r.error.is_some())
    );
    assert!(mgr.activity(0).is_empty());
    assert_eq!(mgr.activity(2).len(), 2);
    assert!(
        mgr.activity(2)
            .iter()
            .all(|r| r.1.state == TransferState::Failed && r.1.error.is_some())
    );
}

#[tokio::test]
async fn editor_keeps_listening_after_failed_save() {
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager();
    let mut editor =
        ExternalEditorSession::start(&Fake, &mgr, &RemotePath::new("/report"), dir.path())
            .await
            .unwrap();
    let cancel = CancellationToken::new();
    for content in ["fail", "saved"] {
        std::fs::write(&editor.local_path, content).unwrap();
        let event = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            editor.process_next_save(&Fake, &mgr, &cancel),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        match content {
            "fail" => assert!(matches!(event, EditorSyncEvent::Error(_))),
            _ => assert!(matches!(event, EditorSyncEvent::Uploaded { bytes: 5, .. })),
        }
    }
}
