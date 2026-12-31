#[path = "common/mock_server.rs"]
mod mock_server;

#[cfg(unix)]
use core_model::{ArchiveFormat, ChecksumAlgo};
use core_model::{Capabilities, CoreError, FileKind, SftpProfile};
#[cfg(unix)]
use core_proto::ChmodOptions;
use core_proto::{FindQuery, NonInteractiveHandler, ProtocolSession, TransferMetrics};
use mock_server::{MockServerConfig, RunningMockServer, generate_test_ed25519_key};
use proto_sftp::{AuthCredentials, connect_sftp};
use russh::keys::encode_pkcs8_pem_encrypted;
use russh::keys::ssh_key::LineEnding;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::sync::Arc;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

fn base_profile(server: &RunningMockServer, kh_dir: &TempDir) -> SftpProfile {
    let mut p = SftpProfile::new(server.host());
    p.port = Some(server.port());
    p.username = Some("tester".into());
    p.use_ssh_config = false;
    p.use_ssh_agent = false;
    p.identities_only = true;
    p.known_hosts_path = Some(kh_dir.path().join("known_hosts"));
    p
}

fn sha256_bytes(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[tokio::test]
async fn auth_password_and_failure() {
    let srv = RunningMockServer::start(MockServerConfig::default()).await;
    let kh = TempDir::new().unwrap();
    let profile = base_profile(&srv, &kh);

    // Wrong password -> AuthFailed
    let bad = AuthCredentials {
        password: Some("wrong".into()),
        passphrase: None,
    };
    let mut ni = NonInteractiveHandler::tofu();
    ni.password = Some("wrong".into());
    let err = match connect_sftp(&profile, &bad, Arc::new(ni)).await {
        Ok(_) => panic!("expected auth failure"),
        Err(e) => e,
    };
    assert!(matches!(err, CoreError::AuthFailed(_)), "got {err:?}");

    // Correct password -> success
    let good = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let sess = connect_sftp(&profile, &good, Arc::new(NonInteractiveHandler::tofu()))
        .await
        .expect("password auth");
    assert!(sess.is_alive());
}

#[tokio::test]
async fn publickey_only_cannot_fall_back_to_a_valid_password() {
    let srv = RunningMockServer::start(MockServerConfig::default()).await;
    let dir = TempDir::new().unwrap();
    let mut profile = base_profile(&srv, &dir);
    let wrong = generate_test_ed25519_key(89);
    let file = dir.path().join("wrong_key");
    std::fs::write(&file, wrong.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    profile.identity_file = Some(file);
    profile.set_ssh_key_only(true);
    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let result = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu())).await;
    assert!(matches!(result, Err(CoreError::AuthFailed(_))));
    profile.set_ssh_key_only(false);
    assert!(
        connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu()))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn auth_ed25519_unencrypted_and_encrypted_keys() {
    let key = generate_test_ed25519_key(42);
    let mut cfg = MockServerConfig::default();
    cfg.password = None;
    cfg.authorized_keys = vec![key.public_key().clone()];
    let srv = RunningMockServer::start(cfg).await;

    let tmp = TempDir::new().unwrap();
    let unenc_path = tmp.path().join("id_ed25519");
    let enc_path = tmp.path().join("id_ed25519_enc");

    let pem_unenc = key.to_openssh(LineEnding::LF).unwrap();
    std::fs::write(&unenc_path, pem_unenc.as_bytes()).unwrap();

    let mut enc_buf = Vec::new();
    encode_pkcs8_pem_encrypted(&key, b"pass456", 16, &mut enc_buf).unwrap();
    std::fs::write(&enc_path, &enc_buf).unwrap();

    // 1. Unencrypted key
    let mut p1 = base_profile(&srv, &tmp);
    p1.identity_file = Some(unenc_path);
    let s1 = connect_sftp(
        &p1,
        &AuthCredentials::default(),
        Arc::new(NonInteractiveHandler::tofu()),
    )
    .await
    .expect("unencrypted key auth");
    assert!(s1.is_alive());

    // 2. Encrypted key with passphrase callback
    let mut p2 = base_profile(&srv, &tmp);
    p2.identity_file = Some(enc_path);
    let mut handler = NonInteractiveHandler::tofu();
    handler.passphrase = Some("pass456".into());
    let s2 = connect_sftp(&p2, &AuthCredentials::default(), Arc::new(handler))
        .await
        .expect("encrypted key auth");
    assert!(s2.is_alive());
}

#[tokio::test]
async fn auth_keyboard_interactive_and_partial_mfa_chain() {
    let key = generate_test_ed25519_key(99);
    let tmp = TempDir::new().unwrap();
    let key_path = tmp.path().join("id_mfa");
    std::fs::write(
        &key_path,
        key.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();

    // 1. Pure keyboard-interactive 2FA
    let mut cfg1 = MockServerConfig::default();
    cfg1.password = None;
    cfg1.mfa_code = Some("842910".into());
    let srv1 = RunningMockServer::start(cfg1).await;
    let p1 = base_profile(&srv1, &tmp);
    let mut h1 = NonInteractiveHandler::tofu();
    h1.keyboard_interactive_answers = vec!["842910".into()];
    let s1 = connect_sftp(&p1, &AuthCredentials::default(), Arc::new(h1))
        .await
        .expect("keyboard-interactive auth");
    assert!(s1.is_alive());

    // 2. Partial-auth chain: publickey -> partial_success -> keyboard-interactive
    let mut cfg2 = MockServerConfig::default();
    cfg2.password = None;
    cfg2.authorized_keys = vec![key.public_key().clone()];
    cfg2.mfa_code = Some("551234".into());
    cfg2.require_pubkey_and_mfa = true;
    let srv2 = RunningMockServer::start(cfg2).await;

    let mut p2 = base_profile(&srv2, &tmp);
    p2.identity_file = Some(key_path);
    let mut h2 = NonInteractiveHandler::tofu();
    h2.keyboard_interactive_answers = vec!["551234".into()];
    let s2 = connect_sftp(&p2, &AuthCredentials::default(), Arc::new(h2))
        .await
        .expect("partial auth MFA chain");
    assert!(s2.is_alive());
}

#[tokio::test]
async fn known_hosts_tofu_and_mitm_key_change_detection() {
    let mut cfg1 = MockServerConfig::default();
    cfg1.host_seed = [11u8; 32];
    let srv1 = RunningMockServer::start(cfg1).await;
    let kh_dir = TempDir::new().unwrap();
    let kh_path = kh_dir.path().join("known_hosts");

    let mut profile = base_profile(&srv1, &kh_dir);
    profile.known_hosts_path = Some(kh_path.clone());
    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };

    // Strict handler rejects unknown host key
    let strict_err =
        match connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::strict())).await {
            Ok(_) => panic!("strict should reject unknown key"),
            Err(e) => e,
        };
    assert!(matches!(strict_err, CoreError::HostKeyRejected(_)));

    // TOFU saves host key to known_hosts
    let _s = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu()))
        .await
        .expect("TOFU save");
    let saved = std::fs::read_to_string(&kh_path).unwrap();
    assert!(!saved.trim().is_empty());

    // Subsequent strict connection succeeds because key matches known_hosts
    let _s2 = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::strict()))
        .await
        .expect("strict matches saved known_hosts");

    // Simulate MITM: start another server on the exact same port? We can rewrite known_hosts
    // entry's host/port to match srv2's port with srv1's key!
    let mut cfg2 = MockServerConfig::default();
    cfg2.host_seed = [22u8; 32];
    let srv2 = RunningMockServer::start(cfg2).await;
    let mutated_kh = saved.replace(&srv1.port().to_string(), &srv2.port().to_string());
    std::fs::write(&kh_path, mutated_kh).unwrap();

    let mut p_mitm = base_profile(&srv2, &kh_dir);
    p_mitm.known_hosts_path = Some(kh_path);

    let mitm_err =
        match connect_sftp(&p_mitm, &creds, Arc::new(NonInteractiveHandler::tofu())).await {
            Ok(_) => panic!("MITM key change must be rejected by TOFU"),
            Err(e) => e,
        };
    assert!(
        matches!(mitm_err, CoreError::HostKeyChanged { .. })
            || matches!(mitm_err, CoreError::HostKeyRejected(_)),
        "got {mitm_err:?}"
    );
}

#[tokio::test]
async fn proxy_jump_and_proxy_command_and_ssh_config() {
    let key = generate_test_ed25519_key(55);
    let tmp = TempDir::new().unwrap();
    let key_path = tmp.path().join("id_jump");
    std::fs::write(
        &key_path,
        key.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();

    let mut bastion_cfg = MockServerConfig::default();
    bastion_cfg.username = "bastion".into();
    bastion_cfg.password = None;
    bastion_cfg.authorized_keys = vec![key.public_key().clone()];
    bastion_cfg.host_seed = [31u8; 32];
    let mut edge_cfg = bastion_cfg.clone();
    edge_cfg.host_seed = [33u8; 32];
    let edge = RunningMockServer::start(edge_cfg).await;
    let bastion = RunningMockServer::start(bastion_cfg).await;

    let mut target_cfg = MockServerConfig::default();
    target_cfg.username = "appuser".into();
    target_cfg.password = None;
    target_cfg.authorized_keys = vec![key.public_key().clone()];
    target_cfg.host_seed = [32u8; 32];
    let target = RunningMockServer::start(target_cfg).await;

    // Write ssh_config using alias -> ProxyJump bastion -> target
    let ssh_cfg_path = tmp.path().join("ssh_config");
    {
        let mut f = std::fs::File::create(&ssh_cfg_path).unwrap();
        writeln!(
            f,
            "Host jump-box\n  HostName {}\n  Port {}\n  User bastion\n  IdentityFile {}\n  IdentitiesOnly yes\n\nHost internal-target\n  HostName {}\n  Port {}\n  User appuser\n  IdentityFile {}\n  IdentitiesOnly yes\n  ProxyJump jump-box\n",
            bastion.host(),
            bastion.port(),
            key_path.display(),
            target.host(),
            target.port(),
            key_path.display(),
        )
        .unwrap();
    }

    let mut profile = SftpProfile::new("internal-target");
    profile.ssh_config_path = Some(ssh_cfg_path);
    profile.known_hosts_path = Some(tmp.path().join("known_hosts"));
    profile.use_ssh_agent = false;

    let sess = connect_sftp(
        &profile,
        &AuthCredentials::default(),
        Arc::new(NonInteractiveHandler::tofu()),
    )
    .await
    .expect("ProxyJump connection via ssh_config alias");

    let home = sess.home_dir().await.unwrap();
    sess.touch(&home.join("via_jump.txt")).await.unwrap();
    assert!(target.root().join("via_jump.txt").exists());

    // Two different randomized ports, explicit user and alias on both hops.
    let path = profile.ssh_config_path.as_ref().unwrap();
    let config = std::fs::read_to_string(path).unwrap();
    let config = format!(
        "Host edge\n HostName {}\n IdentityFile {}\n IdentitiesOnly yes\n{}",
        edge.host(),
        key_path.display(),
        config.replace(
            "ProxyJump jump-box",
            &format!(
                "ProxyJump bastion@edge:{},jump-box:{}",
                edge.port(),
                bastion.port()
            )
        )
    );
    std::fs::write(path, &config).unwrap();
    let double = connect_sftp(
        &profile,
        &AuthCredentials::default(),
        Arc::new(NonInteractiveHandler::tofu()),
    )
    .await
    .expect("two hops");
    assert!(double.exists(&home.join("via_jump.txt")).await.unwrap());

    let args = double.open_terminal_args(&home);
    assert!(args.windows(2).any(|w| w == ["--", "internal-target"]));
    assert!(args.windows(2).any(|w| w == ["-F", path.to_str().unwrap()]));
    let route = format!("bastion@edge:{},jump-box:{}", edge.port(), bastion.port());
    assert!(args.windows(2).any(|w| w == ["-J", &route]));

    // The target is directly reachable. Breaking either hop must fail the operation.
    for port in [edge.port(), bastion.port()] {
        let guard = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed = guard.local_addr().unwrap().port();
        drop(guard);
        std::fs::write(
            path,
            config.replace(&format!(":{port}"), &format!(":{closed}")),
        )
        .unwrap();
        assert!(
            connect_sftp(
                &profile,
                &AuthCredentials::default(),
                Arc::new(NonInteractiveHandler::tofu())
            )
            .await
            .is_err()
        );
    }
    std::fs::write(path, config.replace(",jump-box", ",,jump-box")).unwrap();
    assert!(
        connect_sftp(
            &profile,
            &AuthCredentials::default(),
            Arc::new(NonInteractiveHandler::tofu())
        )
        .await
        .is_err()
    );

    // Also test ProxyCommand using /usr/bin/nc
    #[cfg(unix)]
    {
        let mut pc_profile = base_profile(&target, &tmp);
        pc_profile.username = Some("appuser".into());
        pc_profile.identity_file = Some(key_path);
        pc_profile.proxy_command = Some("nc %h %p".into());
        let pc_sess = connect_sftp(
            &pc_profile,
            &AuthCredentials::default(),
            Arc::new(NonInteractiveHandler::tofu()),
        )
        .await
        .expect("ProxyCommand connection");
        assert!(pc_sess.exists(&home.join("via_jump.txt")).await.unwrap());
    }
}

#[tokio::test]
async fn full_sftp_operations_and_remote_exec_features() {
    let srv = RunningMockServer::start(MockServerConfig::default()).await;
    let kh = TempDir::new().unwrap();
    let profile = base_profile(&srv, &kh);
    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let sess = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu()))
        .await
        .expect("connect");

    let caps = sess.capabilities();
    assert!(caps.contains(
        Capabilities::LIST
            | Capabilities::POSIX_RENAME
            | Capabilities::HARDLINK
            | Capabilities::QUOTA
    ));

    let root = sess.home_dir().await.unwrap();
    assert_eq!(sess.canonicalize(&root.join(".")).await.unwrap(), root);

    // mkdir & mkdir_all & touch
    let nested = root.join("a/b/c");
    sess.mkdir_all(&nested, Some(0o755)).await.unwrap();
    assert!(sess.exists(&nested).await.unwrap());

    let f1 = nested.join("hello.txt");
    sess.touch(&f1).await.unwrap();
    assert_eq!(sess.stat(&f1).await.unwrap().kind, FileKind::File);

    // list_stream with small batch size over 20 files + symlink
    let list_dir = root.join("many");
    sess.mkdir(&list_dir, None).await.unwrap();
    for i in 0..22 {
        sess.touch(&list_dir.join(format!("item_{i:02}.dat")))
            .await
            .unwrap();
    }
    #[cfg(unix)]
    {
        let link_to_dir = list_dir.join("dir_link");
        sess.symlink(&link_to_dir, "../a").await.unwrap();
        assert_eq!(sess.readlink(&link_to_dir).await.unwrap(), "../a");
        assert_eq!(
            sess.lstat(&link_to_dir).await.unwrap().kind,
            FileKind::Symlink
        );
    }

    let mut rx = sess.list_stream(&list_dir, 5).await.unwrap();
    let mut batches = 0usize;
    let mut entries = Vec::new();
    while let Some(b) = rx.recv().await {
        batches += 1;
        entries.extend(b.unwrap());
    }
    assert!(batches >= 4);
    assert_eq!(entries.len(), 22 + usize::from(cfg!(unix)));
    #[cfg(unix)]
    {
        let link_entry = entries.iter().find(|e| e.name == "dir_link").unwrap();
        assert_eq!(link_entry.kind, FileKind::Symlink);
        assert_eq!(link_entry.resolved_kind, Some(FileKind::Directory));
    }

    // posix_rename overwriting existing target
    let r_old = root.join("old.txt");
    let r_new = root.join("new.txt");
    std::fs::write(srv.root().join("old.txt"), b"from_old").unwrap();
    std::fs::write(srv.root().join("new.txt"), b"old_target").unwrap();
    sess.rename(&r_old, &r_new).await.unwrap();
    assert!(!sess.exists(&r_old).await.unwrap());
    assert_eq!(
        std::fs::read(srv.root().join("new.txt")).unwrap(),
        b"from_old"
    );

    // hardlink
    let hl = root.join("new_hardlink.txt");
    sess.hardlink(&r_new, &hl).await.unwrap();
    assert_eq!(
        std::fs::read(srv.root().join("new_hardlink.txt")).unwrap(),
        b"from_old"
    );

    // chmod recursive with files_only
    #[cfg(unix)]
    {
        sess.chmod(
            &root.join("a"),
            ChmodOptions {
                mode: 0o640,
                recursive: true,
                dirs_only: false,
                files_only: true,
            },
        )
        .await
        .unwrap();
        let f1_meta = sess.stat(&f1).await.unwrap();
        assert_eq!(f1_meta.metadata.permissions.unwrap().rwx_bits(), 0o640);
    }

    // set_timestamps
    sess.set_timestamps(&r_new, Some(1_700_000_000), Some(1_700_000_123))
        .await
        .unwrap();
    let st = sess.stat(&r_new).await.unwrap();
    assert_eq!(st.metadata.mtime.unwrap().timestamp(), 1_700_000_123);

    // quota
    let quota = sess.quota(&root).await.unwrap().expect("quota available");
    assert!(quota.total_bytes > 0);

    // read_range
    let slice = sess.read_range(&r_new, 5, 3).await.unwrap();
    assert_eq!(slice.as_ref(), b"old");

    // server_copy, compress, uncompress, checksum
    #[cfg(unix)]
    {
        let cp_dst = root.join("copied.txt");
        sess.server_copy(&r_new, &cp_dst, false).await.unwrap();
        assert_eq!(
            std::fs::read(srv.root().join("copied.txt")).unwrap(),
            b"from_old"
        );

        let expected_sha = sha256_bytes(b"from_old");
        assert_eq!(
            sess.checksum(&cp_dst, ChecksumAlgo::Sha256).await.unwrap(),
            expected_sha
        );

        let archive = root.join("bundle.tar.gz");
        sess.compress(
            &[r_new.clone(), cp_dst.clone()],
            &archive,
            ArchiveFormat::TarGz,
        )
        .await
        .unwrap();
        let extract_dir = root.join("extracted");
        sess.uncompress(&archive, &extract_dir).await.unwrap();
        assert!(sess.exists(&extract_dir.join("new.txt")).await.unwrap());
        assert!(sess.exists(&extract_dir.join("copied.txt")).await.unwrap());
    }

    // find
    let found = sess
        .find(
            &list_dir,
            &FindQuery {
                name_glob: Some("item_0*.dat".into()),
                kind: Some(FileKind::File),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found.len(), 10);

    // exec_command & open_terminal_args
    let exec_out = sess.exec_command("echo mysftp_ok").await.unwrap();
    assert_eq!(exec_out.exit_code, Some(0));
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout).trim(),
        "mysftp_ok"
    );
    let term_args = sess.open_terminal_args(&root);
    assert!(term_args.iter().any(|a| a.contains("exec $SHELL -l")));

    // remove_recursive
    let removed = sess.remove_recursive(&list_dir).await.unwrap();
    assert!(removed >= 23 + u64::from(cfg!(unix)));
    assert!(!sess.exists(&list_dir).await.unwrap());
}

#[tokio::test]
async fn pipelined_transfer_4mb_with_short_reads_and_cancel() {
    transfer_round_trip().await;
}

async fn transfer_round_trip() {
    let mut cfg = MockServerConfig::default();
    cfg.simulate_short_reads = true;
    let srv = RunningMockServer::start(cfg).await;
    let tmp = TempDir::new().unwrap();
    let mut profile = base_profile(&srv, &tmp);
    profile.pipeline_depth = 16;
    profile.chunk_size = 32 * 1024;

    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let sess = connect_sftp(&profile, &creds, Arc::new(NonInteractiveHandler::tofu()))
        .await
        .unwrap();
    let root = sess.home_dir().await.unwrap();

    // 4 MiB deterministic payload
    let payload: Vec<u8> = (0..(4 * 1024 * 1024))
        .map(|i| ((i * 31 + (i >> 8)) & 0xff) as u8)
        .collect();
    let expected_hash = sha256_bytes(&payload);
    let src_local = tmp.path().join("upload_4mb.bin");
    std::fs::write(&src_local, &payload).unwrap();

    let remote_file = root.join("payload_4mb.bin");
    let up_metrics = Arc::new(TransferMetrics::new(payload.len() as u64));
    let up_bytes = sess
        .upload_from_file(
            &src_local,
            &remote_file,
            0,
            Some(0o644),
            Arc::clone(&up_metrics),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(up_bytes, payload.len() as u64);
    assert_eq!(
        up_metrics.snapshot().bytes_transferred,
        payload.len() as u64
    );

    let dst_local = tmp.path().join("download_4mb.bin");
    let dl_metrics = Arc::new(TransferMetrics::new(payload.len() as u64));
    let dl_bytes = sess
        .download_to_file(
            &remote_file,
            &dst_local,
            0,
            Arc::clone(&dl_metrics),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(dl_bytes, payload.len() as u64);
    let downloaded = std::fs::read(&dst_local).unwrap();
    assert_eq!(sha256_bytes(&downloaded), expected_hash);

    // Pre-cancelled token returns Cancelled
    let pre_cancel = CancellationToken::new();
    pre_cancel.cancel();
    let cancel_err = sess
        .download_to_file(
            &remote_file,
            &tmp.path().join("cancelled.bin"),
            0,
            Arc::new(TransferMetrics::default()),
            None,
            pre_cancel,
        )
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, CoreError::Cancelled));
}

/// The loopback fixture supplies its own aliases, keys and known_hosts.
#[tokio::test]
#[ignore = "run via scripts/test-ssh-loopback.py"]
async fn openssh_loopback_round_trip() {
    let config = std::path::PathBuf::from(std::env::var_os("OREOTERM_TEST_SSH_CONFIG").unwrap());
    let mut p = SftpProfile::new("target");
    p.ssh_config_path = Some(config.clone());
    p.set_ssh_key_only(true);
    // The fixture pins IdentityAgent to "none" or its private ssh-agent socket.
    let session = connect_sftp(
        &p,
        &AuthCredentials::default(),
        Arc::new(NonInteractiveHandler::default()),
    )
    .await
    .unwrap();
    let root = core_model::RemotePath::new(config.parent().unwrap().to_str().unwrap());
    let marker = root.join("fixture.txt");
    assert!(session.exists(&marker).await.unwrap());
    let mut from_files = session.open_terminal_args(&root);
    assert!(from_files.pop().unwrap().starts_with("cd "));
    for args in [proto_sftp::ssh_config::terminal_args(&p, None), from_files] {
        assert!(
            args.iter()
                .any(|s| s == "-oPreferredAuthentications=publickey")
        );
        let result = std::process::Command::new("/usr/bin/ssh")
            .args(args)
            .arg("printf jump-ok")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"jump-ok");
    }
    // Even with the destination reachable, an invalid first hop must stop OpenSSH.
    p.proxy_jump = Some("edge:0".into());
    let result = std::process::Command::new("/usr/bin/ssh")
        .args(proto_sftp::ssh_config::terminal_args(&p, None))
        .arg("printf unexpected")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
}

/// Run alone so the RSS samples include just this process (client + mock server).
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "run alone with --ignored --nocapture to measure RSS"]
async fn measure_sftp_memory() {
    fn rss_kib() -> usize {
        let sample = std::process::Command::new("/bin/ps")
            .args(["-p", &std::process::id().to_string(), "-o", "rss="])
            .output()
            .unwrap();
        std::str::from_utf8(&sample.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
    for round in 1..=3 {
        let idle = rss_kib();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let sampler = std::thread::spawn(move || {
            let mut peak = idle;
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(std::time::Duration::from_millis(10))
            {
                peak = peak.max(rss_kib());
            }
            peak
        });
        transfer_round_trip().await;
        tx.send(()).unwrap();
        let peak = sampler.join().unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let closed = rss_kib();
        println!("round {round} RSS KiB idle {idle} peak {peak} after drop {closed}");
    }
}
