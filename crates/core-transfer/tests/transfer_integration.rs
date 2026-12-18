#[path = "../../proto-sftp/tests/common/mock_server.rs"]
mod mock_server;

use core_model::{ChecksumAlgo, ConflictPolicy, SftpProfile, TransferOptions};
use core_proto::{NonInteractiveHandler, ProtocolSession};
use core_store::AppStore;
use core_transfer::{
    EditorSyncEvent, ExternalEditorSession, SyncCompareMode, SyncDirection, SyncOptions,
    TokenBucketLimiter, TransferManager, compute_local_checksum, execute_sync, part_file_path,
    plan_sync,
};
use mock_server::{MockServerConfig, RunningMockServer};
use proto_sftp::{AuthCredentials, connect_sftp};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

async fn setup() -> (RunningMockServer, TempDir, proto_sftp::SftpSessionHandle, Arc<TransferManager>) {
    let srv = RunningMockServer::start(MockServerConfig::default()).await;
    let tmp = TempDir::new().unwrap();
    let mut profile = SftpProfile::new(srv.host());
    profile.port = Some(srv.port());
    profile.username = Some("tester".into());
    profile.use_ssh_config = false;
    profile.use_ssh_agent = false;
    profile.identities_only = true;
    profile.known_hosts_path = Some(tmp.path().join("known_hosts"));

    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let ih = Arc::new(NonInteractiveHandler::tofu());
    let sess = connect_sftp(&profile, &creds, ih.clone()).await.unwrap();
    let store = Arc::new(AppStore::open_in_memory().unwrap());
    let mgr = Arc::new(TransferManager::new(4, Some(store), ih));
    (srv, tmp, sess, mgr)
}

#[tokio::test]
async fn resume_conflict_policies_and_rate_limiter() {
    let (srv, tmp, sess, mgr) = setup().await;
    let root = sess.home_dir().await.unwrap();

    // 1. Download resume from existing `.part` file
    let data: Vec<u8> = (0..(256 * 1024)).map(|i| (i % 251) as u8).collect();
    std::fs::write(srv.root().join("big.bin"), &data).unwrap();
    let dest = tmp.path().join("big.bin");
    let part = part_file_path(&dest);
    std::fs::write(&part, &data[..64 * 1024]).unwrap();

    let resume_opts = TransferOptions {
        conflict_policy: ConflictPolicy::Resume,
        verify_checksum: Some(ChecksumAlgo::Sha256),
        ..Default::default()
    };
    let rec = mgr
        .download_file(
            &sess,
            &root.join("big.bin"),
            &dest,
            &resume_opts,
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(rec.transferred_bytes, data.len() as u64);
    assert!(!part.exists());
    assert_eq!(std::fs::read(&dest).unwrap(), data);

    // 2. Upload resume from partial remote file
    let up_src = tmp.path().join("up.bin");
    std::fs::write(&up_src, &data).unwrap();
    std::fs::write(srv.root().join("up.bin"), &data[..100_000]).unwrap();
    let ul_rec = mgr
        .upload_file(
            &sess,
            &up_src,
            &root.join("up.bin"),
            &resume_opts,
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(ul_rec.transferred_bytes, data.len() as u64);
    assert_eq!(std::fs::read(srv.root().join("up.bin")).unwrap(), data);

    // 3. ConflictPolicy::Rename & Skip
    let small_local = tmp.path().join("note.txt");
    std::fs::write(&small_local, b"new content").unwrap();
    std::fs::write(srv.root().join("note.txt"), b"existing").unwrap();

    let rename_opts = TransferOptions {
        conflict_policy: ConflictPolicy::Rename,
        ..Default::default()
    };
    let r1 = mgr
        .upload_file(
            &sess,
            &small_local,
            &root.join("note.txt"),
            &rename_opts,
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(r1.remote_path.file_name(), Some("note (1).txt"));
    assert_eq!(
        std::fs::read(srv.root().join("note (1).txt")).unwrap(),
        b"new content"
    );

    let skip_opts = TransferOptions {
        conflict_policy: ConflictPolicy::Skip,
        ..Default::default()
    };
    let r_skip = mgr
        .upload_file(
            &sess,
            &small_local,
            &root.join("note.txt"),
            &skip_opts,
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(r_skip.transferred_bytes, 0);
    assert_eq!(std::fs::read(srv.root().join("note.txt")).unwrap(), b"existing");

    // 4. Rate limiter test (~128 KiB at 256 KiB/s -> observable throttle)
    let lim = Arc::new(TokenBucketLimiter::new(Some(256 * 1024)));
    let dl_lim = tmp.path().join("throttled.bin");
    let t0 = Instant::now();
    mgr.download_file(
        &sess,
        &root.join("big.bin"),
        &dl_lim,
        &TransferOptions::default(),
        Some(lim),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed >= Duration::from_millis(300),
        "expected throttled transfer >= 300ms, got {elapsed:?}"
    );
    assert_eq!(
        compute_local_checksum(&dl_lim, ChecksumAlgo::Sha256).unwrap(),
        compute_local_checksum(&dest, ChecksumAlgo::Sha256).unwrap()
    );
}

#[tokio::test]
async fn recursive_dir_transfer_and_sync_engine() {
    let (srv, tmp, sess, mgr) = setup().await;
    let root = sess.home_dir().await.unwrap();

    let local_src = tmp.path().join("local_site");
    std::fs::create_dir_all(local_src.join("assets/img")).unwrap();
    std::fs::write(local_src.join("index.html"), b"<h1>hello</h1>").unwrap();
    std::fs::write(local_src.join("assets/img/logo.svg"), b"<svg/>").unwrap();

    let remote_site = root.join("site");
    let recs = mgr
        .upload_dir(
            &sess,
            &local_src,
            &remote_site,
            &TransferOptions::default(),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(recs.len(), 2);
    assert!(srv.root().join("site/assets/img/logo.svg").exists());

    // Add extra remote file and modify local file, then sync Upload with delete_extra=true
    std::fs::write(srv.root().join("site/stale.tmp"), b"remove me").unwrap();
    std::fs::write(local_src.join("index.html"), b"<h1>updated v2</h1>").unwrap();

    let sync_opts = SyncOptions {
        direction: SyncDirection::Upload,
        compare: SyncCompareMode::Checksum,
        delete_extra: true,
        dry_run: false,
    };
    let plan = plan_sync(&sess, &local_src, &remote_site, &sync_opts)
        .await
        .unwrap();
    let report = execute_sync(
        &sess,
        &mgr,
        &plan,
        &sync_opts,
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(report.uploaded, 1);
    assert_eq!(report.deleted, 1);
    assert_eq!(report.skipped, 3); // assets, assets/img, assets/img/logo.svg
    assert!(!srv.root().join("site/stale.tmp").exists());
    assert_eq!(
        std::fs::read(srv.root().join("site/index.html")).unwrap(),
        b"<h1>updated v2</h1>"
    );

    // Download entire directory back to a fresh local folder
    let dl_dir = tmp.path().join("site_backup");
    let dl_recs = mgr
        .download_dir(
            &sess,
            &remote_site,
            &dl_dir,
            &TransferOptions::default(),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(dl_recs.len(), 2);
    assert_eq!(
        std::fs::read(dl_dir.join("index.html")).unwrap(),
        b"<h1>updated v2</h1>"
    );
}

#[tokio::test]
async fn external_editor_session_auto_uploads_on_save() {
    let (srv, tmp, sess, mgr) = setup().await;
    let root = sess.home_dir().await.unwrap();

    std::fs::write(srv.root().join("config.toml"), b"port = 8080\n").unwrap();
    let remote = root.join("config.toml");

    let work_dir = tmp.path().join("editor_tmp");
    let mut editor = ExternalEditorSession::start(&sess, &mgr, &remote, &work_dir)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&editor.local_path).unwrap(), b"port = 8080\n");

    // Simulate external editor saving modified file
    let local_edit_path = editor.local_path.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        std::fs::write(&local_edit_path, b"port = 9090\n").unwrap();
    });

    let cancel = CancellationToken::new();
    let ev = tokio::time::timeout(
        Duration::from_secs(5),
        editor.process_next_save(&sess, &mgr, &cancel),
    )
    .await
    .expect("watcher timeout")
    .unwrap()
    .expect("expected upload event");

    assert!(matches!(ev, EditorSyncEvent::Uploaded { .. }));
    assert_eq!(
        std::fs::read(srv.root().join("config.toml")).unwrap(),
        b"port = 9090\n"
    );
}
