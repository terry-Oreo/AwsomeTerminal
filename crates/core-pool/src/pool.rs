use core_model::{CoreError, CoreResult, SftpProfile};
use core_proto::{InteractionHandler, ProtocolSession};
use proto_sftp::{AuthCredentials, ResolvedSftpConfig, SftpSessionHandle, SshConnection};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::ops::Deref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};
use tracing::{debug, warn};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    host: String,
    port: u16,
    username: String,
}

impl PoolKey {
    fn from_cfg(cfg: &ResolvedSftpConfig) -> Self {
        Self {
            host: cfg.hostname.clone(),
            port: cfg.port,
            username: cfg.username.clone(),
        }
    }
}

struct ManagedConn {
    conn: Arc<SshConnection>,
    channels: AtomicUsize,
}

struct IdleSession {
    session: SftpSessionHandle,
    managed: Arc<ManagedConn>,
    returned_at: Instant,
}

struct ProfilePoolState {
    connections: Vec<Arc<ManagedConn>>,
    idle_sessions: VecDeque<IdleSession>,
}

struct ProfilePool {
    state: Mutex<ProfilePoolState>,
    permits: Arc<Semaphore>,
    notify: Notify,
    max_connections: usize,
    max_channels_per_conn: usize,
}

impl ProfilePool {
    fn new(max_connections: usize, max_channels_per_conn: usize) -> Self {
        let max_total = (max_connections.max(1)) * (max_channels_per_conn.max(1));
        Self {
            state: Mutex::new(ProfilePoolState {
                connections: Vec::new(),
                idle_sessions: VecDeque::new(),
            }),
            permits: Arc::new(Semaphore::new(max_total)),
            notify: Notify::new(),
            max_connections: max_connections.max(1),
            max_channels_per_conn: max_channels_per_conn.max(1),
        }
    }

    fn reap_idle(&self, max_idle: Duration) {
        let now = Instant::now();
        let mut guard = self.state.lock().expect("pool mutex poisoned");
        let mut removed = Vec::new();
        let mut kept = VecDeque::with_capacity(guard.idle_sessions.len());
        while let Some(item) = guard.idle_sessions.pop_front() {
            if item.session.is_alive() && now.duration_since(item.returned_at) < max_idle {
                kept.push_back(item);
            } else {
                removed.push(item.managed);
            }
        }
        guard.idle_sessions = kept;
        for m in removed {
            m.channels.fetch_sub(1, Ordering::Relaxed);
        }
        guard.connections.retain(|c| c.conn.is_alive());
    }
}

/// RAII handle wrapping a borrowed `SftpSessionHandle`; returns healthy sessions to the pool on drop.
pub struct PooledSftpSession {
    session: Option<SftpSessionHandle>,
    managed: Option<Arc<ManagedConn>>,
    pool: Arc<ProfilePool>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Deref for PooledSftpSession {
    type Target = SftpSessionHandle;

    fn deref(&self) -> &Self::Target {
        self.session.as_ref().expect("session present until drop")
    }
}

impl AsRef<SftpSessionHandle> for PooledSftpSession {
    fn as_ref(&self) -> &SftpSessionHandle {
        self
    }
}

impl Drop for PooledSftpSession {
    fn drop(&mut self) {
        if let (Some(session), Some(managed)) = (self.session.take(), self.managed.take()) {
            if session.is_alive() {
                if let Ok(mut guard) = self.pool.state.lock() {
                    guard.idle_sessions.push_back(IdleSession {
                        session,
                        managed,
                        returned_at: Instant::now(),
                    });
                }
            } else {
                managed.channels.fetch_sub(1, Ordering::Relaxed);
                debug!("discarding dead SFTP session on return to pool");
            }
            self.pool.notify.notify_one();
        }
    }
}

/// Multi-profile SSH/SFTP connection pool and channel multiplexer.
pub struct SftpPool {
    pools: Mutex<HashMap<PoolKey, Arc<ProfilePool>>>,
    max_channels_per_conn: usize,
    idle_ttl: Duration,
}

impl Default for SftpPool {
    fn default() -> Self {
        Self::new(4, Duration::from_secs(120))
    }
}

impl SftpPool {
    pub fn new(max_channels_per_conn: usize, idle_ttl: Duration) -> Self {
        Self {
            pools: Mutex::new(HashMap::new()),
            max_channels_per_conn: max_channels_per_conn.max(1),
            idle_ttl,
        }
    }

    /// Spawns a background reaper task that prunes idle sessions older than `idle_ttl`.
    pub fn spawn_reaper(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let pool = Arc::clone(self);
        let interval_dur = (pool.idle_ttl / 2).max(Duration::from_secs(5));
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(interval_dur);
            loop {
                interval.tick().await;
                pool.reap_idle();
            }
        })
    }

    pub fn reap_idle(&self) {
        let pools: Vec<Arc<ProfilePool>> = {
            let guard = self.pools.lock().expect("pools mutex poisoned");
            guard.values().cloned().collect()
        };
        for p in pools {
            p.reap_idle(self.idle_ttl);
        }
    }

    /// Returns the number of live underlying SSH transport connections for `profile`.
    pub fn active_connection_count(&self, profile: &SftpProfile) -> CoreResult<usize> {
        let cfg = ResolvedSftpConfig::from_profile(profile)?;
        let key = PoolKey::from_cfg(&cfg);
        let guard = self.pools.lock().expect("pools mutex poisoned");
        Ok(guard.get(&key).map_or(0, |p| {
            let mut st = p.state.lock().expect("pool mutex poisoned");
            st.connections.retain(|c| c.conn.is_alive());
            st.connections.len()
        }))
    }

    /// Acquires a pooled SFTP session for `profile`, multiplexing channels or connecting as needed.
    pub async fn acquire(
        &self,
        profile: &SftpProfile,
        creds: &AuthCredentials,
        interaction: Arc<dyn InteractionHandler>,
    ) -> CoreResult<PooledSftpSession> {
        let cfg = ResolvedSftpConfig::from_profile(profile)?;
        let key = PoolKey::from_cfg(&cfg);

        let profile_pool = {
            let mut guard = self.pools.lock().expect("pools mutex poisoned");
            guard
                .entry(key)
                .or_insert_with(|| {
                    Arc::new(ProfilePool::new(
                        cfg.max_connections,
                        self.max_channels_per_conn,
                    ))
                })
                .clone()
        };

        let permit = Arc::clone(&profile_pool.permits)
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Disconnected("pool closed".into()))?;

        // 1. Try reusing an existing healthy idle SFTP session.
        loop {
            let candidate = {
                let mut guard = profile_pool.state.lock().expect("pool mutex poisoned");
                guard.idle_sessions.pop_front()
            };
            let Some(idle) = candidate else {
                break;
            };
            if idle.session.is_alive() {
                return Ok(PooledSftpSession {
                    session: Some(idle.session),
                    managed: Some(idle.managed),
                    pool: profile_pool,
                    _permit: permit,
                });
            } else {
                idle.managed.channels.fetch_sub(1, Ordering::Relaxed);
            }
        }

        // 2. Try multiplexing a new SFTP channel on an existing healthy SSH connection
        //    under `max_channels_per_conn`.
        let existing_conns: Vec<Arc<ManagedConn>> = {
            let mut guard = profile_pool.state.lock().expect("pool mutex poisoned");
            guard.connections.retain(|c| c.conn.is_alive());
            guard
                .connections
                .iter()
                .filter(|c| c.channels.load(Ordering::Relaxed) < profile_pool.max_channels_per_conn)
                .cloned()
                .collect()
        };

        for managed in existing_conns {
            match SftpSessionHandle::open(Arc::clone(&managed.conn)).await {
                Ok(session) => {
                    managed.channels.fetch_add(1, Ordering::Relaxed);
                    return Ok(PooledSftpSession {
                        session: Some(session),
                        managed: Some(managed),
                        pool: profile_pool,
                        _permit: permit,
                    });
                }
                Err(err) => {
                    warn!("multiplexed channel open failed on existing conn: {err}");
                }
            }
        }

        // 3. Open a fresh SSH connection (and evict oldest if at max_connections).
        let conn = Arc::new(SshConnection::connect(cfg, creds, interaction).await?);
        let session = SftpSessionHandle::open(Arc::clone(&conn)).await?;
        let managed = Arc::new(ManagedConn {
            conn,
            channels: AtomicUsize::new(1),
        });

        {
            let mut guard = profile_pool.state.lock().expect("pool mutex poisoned");
            guard.connections.retain(|c| c.conn.is_alive());
            if guard.connections.len() >= profile_pool.max_connections {
                guard.connections.remove(0);
            }
            guard.connections.push(Arc::clone(&managed));
        }

        Ok(PooledSftpSession {
            session: Some(session),
            managed: Some(managed),
            pool: profile_pool,
            _permit: permit,
        })
    }

    /// Runs an idempotent async operation with automatic reconnect retry on `Disconnected`/`Timeout`.
    pub async fn with_retry<T, F, Fut>(
        &self,
        profile: &SftpProfile,
        creds: &AuthCredentials,
        interaction: Arc<dyn InteractionHandler>,
        attempts: usize,
        mut op: F,
    ) -> CoreResult<T>
    where
        F: FnMut(PooledSftpSession) -> Fut,
        Fut: Future<Output = CoreResult<T>>,
    {
        let mut last_err = None;
        for attempt in 0..attempts.max(1) {
            let session = self
                .acquire(profile, creds, Arc::clone(&interaction))
                .await?;
            match op(session).await {
                Ok(val) => return Ok(val),
                Err(err) if err.is_retryable() && attempt + 1 < attempts.max(1) => {
                    warn!("retryable SFTP error on attempt {}: {err}", attempt + 1);
                    last_err = Some(err);
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_err.unwrap_or_else(|| CoreError::Other("retry failed".into())))
    }
}
