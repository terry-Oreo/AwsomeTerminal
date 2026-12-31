#[path = "../../proto-sftp/tests/common/mock_server.rs"]
mod mock_server;

use core_model::{RemotePath, SftpProfile};
use core_proto::{NonInteractiveHandler, ProtocolSession};
use core_vfs::SftpNfsVfs;
#[cfg(target_os = "macos")]
use core_vfs::mount_remote_folder;
use mock_server::{MockServerConfig, RunningMockServer};
use nfsserve::nfs::{sattr3, set_atime, set_gid3, set_mode3, set_mtime, set_size3, set_uid3};
use nfsserve::vfs::NFSFileSystem;
use proto_sftp::{AuthCredentials, connect_sftp};
use std::sync::Arc;
use tempfile::TempDir;

async fn setup_session() -> (
    RunningMockServer,
    TempDir,
    Arc<dyn ProtocolSession>,
    RemotePath,
) {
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
    let sess = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu()))
        .await
        .unwrap();
    let root = sess.home_dir().await.unwrap();
    (srv, tmp, Arc::new(sess), root)
}

#[tokio::test]
async fn lazy_mount_does_not_download_until_read() {
    let (srv, tmp, sess, root) = setup_session().await;
    for i in 0..10 {
        let data = vec![b'a' + i as u8; 64 * 1024];
        std::fs::write(srv.root().join(format!("file_{i:02}.txt")), &data).unwrap();
    }

    let vfs = SftpNfsVfs::new(sess, root, tmp.path().join("vfs_cache")).unwrap();

    // Directory listing & getattr over all 10 files must NOT download any file bytes!
    let listing = vfs.readdir(vfs.root_dir(), 0, 50).await.unwrap();
    assert_eq!(listing.entries.len(), 10);
    assert!(listing.end);
    for e in &listing.entries {
        let id = vfs.lookup(vfs.root_dir(), &e.name).await.unwrap();
        let attr = vfs.getattr(id).await.unwrap();
        assert_eq!(attr.size, 64 * 1024);
    }

    let snap_before = vfs.metrics().snapshot();
    assert_eq!(snap_before.hydrated_files, 0);
    assert_eq!(snap_before.bytes_downloaded, 0);

    // Read only file_03.txt -> hydrates ONLY 1 file!
    let id3 = vfs
        .lookup(vfs.root_dir(), &b"file_03.txt"[..].into())
        .await
        .unwrap();
    let (bytes, eof) = vfs.read(id3, 0, 128 * 1024).await.unwrap();
    assert!(eof);
    assert_eq!(bytes, vec![b'd'; 64 * 1024]);

    let snap_after = vfs.metrics().snapshot();
    assert_eq!(snap_after.hydrated_files, 1);
    assert_eq!(snap_after.bytes_downloaded, 64 * 1024);

    // Second read hits local cache without hydrating again
    let (bytes2, _) = vfs.read(id3, 100, 10).await.unwrap();
    assert_eq!(bytes2, vec![b'd'; 10]);
    assert_eq!(vfs.metrics().snapshot().hydrated_files, 1);
    assert!(vfs.metrics().snapshot().cache_hits >= 1);
}

#[tokio::test]
async fn single_flight_concurrent_reads_download_once() {
    let (srv, tmp, sess, root) = setup_session().await;
    let payload: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 251) as u8).collect();
    std::fs::write(srv.root().join("shared.bin"), &payload).unwrap();

    let vfs = SftpNfsVfs::new(sess, root, tmp.path().join("vfs_cache")).unwrap();
    let id = vfs
        .lookup(vfs.root_dir(), &b"shared.bin"[..].into())
        .await
        .unwrap();

    let mut handles = Vec::new();
    for _ in 0..8 {
        let v = vfs.clone();
        handles.push(tokio::spawn(async move {
            v.read(id, 0, 256 * 1024).await.unwrap().0
        }));
    }
    for h in handles {
        let got = h.await.unwrap();
        assert_eq!(got, payload);
    }

    assert_eq!(vfs.metrics().snapshot().hydrated_files, 1);
}

#[tokio::test]
async fn write_back_and_atomic_editor_rename() {
    let (srv, tmp, sess, root) = setup_session().await;
    std::fs::write(srv.root().join("doc.txt"), b"v1 initial").unwrap();

    let vfs = SftpNfsVfs::new(sess, root, tmp.path().join("vfs_cache")).unwrap();
    let doc_id = vfs
        .lookup(vfs.root_dir(), &b"doc.txt"[..].into())
        .await
        .unwrap();

    // 1. In-place truncate + write + flush
    vfs.setattr(
        doc_id,
        sattr3 {
            mode: set_mode3::Void,
            uid: set_uid3::Void,
            gid: set_gid3::Void,
            size: set_size3::size(0),
            atime: set_atime::DONT_CHANGE,
            mtime: set_mtime::DONT_CHANGE,
        },
    )
    .await
    .unwrap();
    vfs.write(doc_id, 0, b"v2 in-place").await.unwrap();
    vfs.flush_all().await.unwrap();
    assert_eq!(
        std::fs::read(srv.root().join("doc.txt")).unwrap(),
        b"v2 in-place"
    );

    // 2. Atomic editor save: create `.doc.txt.tmp` -> write -> rename over `doc.txt`
    let (tmp_id, _) = vfs
        .create(
            vfs.root_dir(),
            &b".doc.txt.tmp"[..].into(),
            sattr3 {
                mode: set_mode3::mode(0o644),
                uid: set_uid3::Void,
                gid: set_gid3::Void,
                size: set_size3::Void,
                atime: set_atime::DONT_CHANGE,
                mtime: set_mtime::DONT_CHANGE,
            },
        )
        .await
        .unwrap();
    vfs.write(tmp_id, 0, b"v3 atomic save").await.unwrap();
    vfs.rename(
        vfs.root_dir(),
        &b".doc.txt.tmp"[..].into(),
        vfs.root_dir(),
        &b"doc.txt"[..].into(),
    )
    .await
    .unwrap();

    assert_eq!(
        std::fs::read(srv.root().join("doc.txt")).unwrap(),
        b"v3 atomic save"
    );
    assert!(!srv.root().join(".doc.txt.tmp").exists());
}

#[tokio::test]
async fn dir_ops_symlink_and_macos_noise_filter() {
    let (srv, tmp, sess, root) = setup_session().await;
    let vfs = SftpNfsVfs::new(sess, root, tmp.path().join("vfs_cache")).unwrap();

    // macOS noise is rejected locally without hitting remote server
    assert!(
        vfs.lookup(vfs.root_dir(), &b".DS_Store"[..].into())
            .await
            .is_err()
    );
    assert!(
        vfs.lookup(vfs.root_dir(), &b"._secret"[..].into())
            .await
            .is_err()
    );
    assert!(
        vfs.create(
            vfs.root_dir(),
            &b".DS_Store"[..].into(),
            sattr3 {
                mode: set_mode3::mode(0o644),
                uid: set_uid3::Void,
                gid: set_gid3::Void,
                size: set_size3::Void,
                atime: set_atime::DONT_CHANGE,
                mtime: set_mtime::DONT_CHANGE,
            },
        )
        .await
        .is_err()
    );
    assert!(!srv.root().join(".DS_Store").exists());

    // mkdir + symlink + readlink + remove
    let (sub_id, _) = vfs.mkdir(vfs.root_dir(), &b"sub"[..].into()).await.unwrap();
    assert!(srv.root().join("sub").is_dir());

    #[cfg(unix)]
    {
        let (link_id, _) = vfs
            .symlink(
                vfs.root_dir(),
                &b"sub_link"[..].into(),
                &b"sub"[..].into(),
                &sattr3 {
                    mode: set_mode3::Void,
                    uid: set_uid3::Void,
                    gid: set_gid3::Void,
                    size: set_size3::Void,
                    atime: set_atime::DONT_CHANGE,
                    mtime: set_mtime::DONT_CHANGE,
                },
            )
            .await
            .unwrap();
        let target = vfs.readlink(link_id).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&target.0), "sub");

        vfs.remove(vfs.root_dir(), &b"sub_link"[..].into())
            .await
            .unwrap();
    }
    let _ = sub_id;
    vfs.remove(vfs.root_dir(), &b"sub"[..].into())
        .await
        .unwrap();
    assert!(!srv.root().join("sub").exists());
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_macos_mount_nfs_smoke() {
    let (srv, tmp, sess, root) = setup_session().await;
    std::fs::write(srv.root().join("alpha.txt"), b"alpha_body").unwrap();
    std::fs::write(srv.root().join("beta.txt"), b"beta_body").unwrap();

    let mount = mount_remote_folder(sess, root, "smoke", Some(tmp.path().to_path_buf()))
        .await
        .expect("mount_nfs loopback without sudo");

    // Listing mounted folder must NOT hydrate file contents
    let entries: Vec<_> = std::fs::read_dir(mount.mount_point())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(entries.contains(&"alpha.txt".to_string()));
    assert!(entries.contains(&"beta.txt".to_string()));
    assert_eq!(mount.metrics_snapshot().hydrated_files, 0);

    // Reading alpha.txt hydrates ONLY alpha.txt
    let got = std::fs::read(mount.mount_point().join("alpha.txt")).unwrap();
    assert_eq!(got, b"alpha_body");
    assert_eq!(mount.metrics_snapshot().hydrated_files, 1);

    // Writing alpha.txt and flushing updates SFTP server
    std::fs::write(mount.mount_point().join("alpha.txt"), b"alpha_edited").unwrap();
    mount.flush_all().await.unwrap();
    assert_eq!(
        std::fs::read(srv.root().join("alpha.txt")).unwrap(),
        b"alpha_edited"
    );

    mount.unmount().await.unwrap();
}
