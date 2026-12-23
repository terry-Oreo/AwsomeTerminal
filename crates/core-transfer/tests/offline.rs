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

#[tokio::test]
async fn waiting_files_survive_reopen_and_keep_one_record_after_rename_or_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let store = Arc::new(core_store::AppStore::open(&db).unwrap());
    let bookmark = uuid::Uuid::new_v4();
    let mgr = TransferManager::new(
        1,
        Some(store.clone()),
        Arc::new(NonInteractiveHandler::strict()),
    )
    .with_bookmark(Some(bookmark));
    let remote = RemotePath::new("/report");
    let path = dir.path().join("report");
    std::fs::write(&path, b"original").unwrap();
    let first = mgr.queue_download(&path, &remote, CancellationToken::new());
    let second = mgr.queue_upload(&path, &remote, CancellationToken::new());
    let reopened = core_store::AppStore::open(&db).unwrap();
    let waiting = reopened.list_transfers(true).unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(
        waiting
            .iter()
            .all(|r| r.bookmark_id == Some(bookmark) && r.state == TransferState::Queued)
    );
    assert_eq!(mgr.activity(0).len(), 2);
    let id = waiting
        .iter()
        .find(|r| r.direction == TransferDirection::Upload)
        .unwrap()
        .id;
    assert!(mgr.cancel(id));
    let opts = TransferOptions {
        conflict_policy: ConflictPolicy::Rename,
        ..Default::default()
    };
    let completed = first.run(&Fake, &opts, None).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
    assert_eq!(std::fs::read(&completed.local_path).unwrap(), b"abcdef");
    assert!(matches!(
        second.run(&Fake, &opts, None).await,
        Err(CoreError::Cancelled)
    ));
    let rows = reopened.list_transfers(false).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.id == completed.id
        && r.local_path == completed.local_path
        && r.state == TransferState::Completed));
    assert!(
        rows.iter()
            .any(|r| r.id == id && r.state == TransferState::Cancelled)
    );
    assert!(reopened.list_transfers(true).unwrap().is_empty());
    assert!(mgr.activity(0).is_empty());

    drop(mgr.queue_download(&path, &remote, CancellationToken::new()));
    let interrupted = reopened.list_transfers(true).unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].state, TransferState::Failed);
}

#[tokio::test]
async fn failures_remain_retryable_after_a_hundred_successes() {
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager().with_bookmark(Some(uuid::Uuid::new_v4()));
    let remote = RemotePath::new("/report");
    drop(mgr.queue_download(
        &dir.path().join("missing"),
        &remote,
        CancellationToken::new(),
    ));
    let failure = mgr.activity(40)[0].1.clone();
    assert_eq!(failure.state, TransferState::Failed);
    for i in 0..100 {
        mgr.download_file(
            &Fake,
            &remote,
            &dir.path().join(i.to_string()),
            &TransferOptions::default(),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    }
    assert_eq!(mgr.snapshot_all().len(), 41);
    assert_eq!(mgr.activity(40)[0].1.id, failure.id);
    mgr.retire_interrupted(failure.id).unwrap();
    assert_eq!(mgr.activity(40).len(), 40);
}

#[tokio::test]
async fn queued_folder_is_recoverable_before_enumeration_and_journals_no_children() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("queue.db");
    let bookmark = uuid::Uuid::new_v4();
    let store = Arc::new(core_store::AppStore::open(&db).unwrap());
    let open_manager = || {
        TransferManager::new(
            2,
            Some(store.clone()),
            Arc::new(NonInteractiveHandler::strict()),
        )
        .with_bookmark(Some(bookmark))
    };
    let dest = dir.path().join("download");
    drop(open_manager().queue_download_dir(&dest, &RemotePath::root(), CancellationToken::new()));
    let reopened = core_store::AppStore::open(&db).unwrap();
    let interrupted = reopened.list_transfers(true).unwrap();
    assert_eq!(interrupted.len(), 1);
    let root = &interrupted[0];
    assert_eq!(root.direction, TransferDirection::DownloadDirectory);
    assert_eq!(root.bookmark_id, Some(bookmark));
    assert!(!dest.exists());
    let mgr = open_manager();
    let retry = mgr.retry(root.clone()).unwrap();
    assert!(mgr.retry(root.clone()).is_err());
    drop(retry);
    assert_eq!(reopened.list_transfers(true).unwrap().len(), 1);
    mgr.retry(root.clone())
        .unwrap()
        .run(&Fake, &TransferOptions::default(), None)
        .await
        .unwrap();
    assert!(reopened.list_transfers(true).unwrap().is_empty());
    assert_eq!(reopened.list_transfers(false).unwrap().len(), 1);
    assert_eq!(std::fs::read(dest.join("report")).unwrap(), b"abcdef");
}

#[tokio::test]
async fn batch_polls_jobs_concurrently_and_drains_started_siblings() {
    let mgr = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::strict()));
    let rendezvous = tokio::sync::Barrier::new(2);
    let jobs = (0..2)
        .map(|n| {
            let barrier = &rendezvous;
            async move {
                barrier.wait().await;
                if n == 0 {
                    Err(CoreError::Cancelled)
                } else {
                    Ok(n)
                }
            }
        })
        .collect();
    let (done, error) =
        tokio::time::timeout(std::time::Duration::from_secs(2), mgr.run_batch(jobs))
            .await
            .unwrap();
    assert_eq!(done, [1]);
    assert!(matches!(error, Some(CoreError::Cancelled)));
}
