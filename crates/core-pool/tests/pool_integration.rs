#[path = "../../proto-sftp/tests/common/mock_server.rs"]
mod mock_server;

use core_model::{RemotePath, SftpProfile};
use core_pool::SftpPool;
use core_proto::{NonInteractiveHandler, ProtocolSession};
use mock_server::{MockServerConfig, RunningMockServer};
use proto_sftp::AuthCredentials;
use std::sync::Arc;
use tempfile::TempDir;

#[tokio::test]
async fn pool_multiplexes_channels_and_scales_when_capped() {
    let srv = RunningMockServer::start(MockServerConfig::default()).await;
    let tmp = TempDir::new().unwrap();
    let mut profile = SftpProfile::new(srv.host());
    profile.port = Some(srv.port());
    profile.username = Some("tester".into());
    profile.use_ssh_config = false;
    profile.use_ssh_agent = false;
    profile.identities_only = true;
    profile.known_hosts_path = Some(tmp.path().join("known_hosts"));
    profile.max_connections = 3;

    let creds = AuthCredentials {
        password: Some("secret123".into()),
        passphrase: None,
    };
    let ih = Arc::new(NonInteractiveHandler::tofu());
    let pool = SftpPool::default();

    // Hold two concurrent SFTP sessions: should multiplex on 1 underlying SSH connection!
    let s1 = pool.acquire(&profile, &creds, ih.clone()).await.unwrap();
    let s2 = pool.acquire(&profile, &creds, ih.clone()).await.unwrap();
    assert_eq!(pool.active_connection_count(&profile).unwrap(), 1);

    let root = s1.home_dir().await.unwrap();
    s1.touch(&root.join("pooled_a.txt")).await.unwrap();
    assert!(s2.exists(&root.join("pooled_a.txt")).await.unwrap());
    drop(s1);
    drop(s2);

    // Next acquire reuses idle session on same connection
    let s3 = pool.acquire(&profile, &creds, ih.clone()).await.unwrap();
    assert_eq!(pool.active_connection_count(&profile).unwrap(), 1);
    assert!(s3.exists(&root.join("pooled_a.txt")).await.unwrap());
    drop(s3);

    // Now test server capping MaxSessions=1 -> pool opens a 2nd SSH connection cleanly!
    let mut capped_cfg = MockServerConfig::default();
    capped_cfg.max_sessions_per_conn = Some(1);
    let capped_srv = RunningMockServer::start(capped_cfg).await;

    let mut p_cap = profile.clone();
    p_cap.port = Some(capped_srv.port());
    let c1 = pool.acquire(&p_cap, &creds, ih.clone()).await.unwrap();
    let c2 = pool.acquire(&p_cap, &creds, ih.clone()).await.unwrap();
    assert_eq!(pool.active_connection_count(&p_cap).unwrap(), 2);
    let c_root = c1.home_dir().await.unwrap();
    assert!(c2.list(&c_root).await.is_ok());

    // with_retry executes cleanly through pool
    let listed = pool
        .with_retry(&p_cap, &creds, ih, 2, |sess| {
            let r = RemotePath::new(c_root.as_str());
            async move { sess.list(&r).await }
        })
        .await
        .unwrap();
    assert!(listed.is_empty());
}
