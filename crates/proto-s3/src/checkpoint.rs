//! The key separates accounts, endpoints and upload layouts without persisting credentials.
//! Each acknowledged part is reused only after hashing the current local bytes.
use crate::{ResolvedS3Config, signer::sha256_hex};
use core_model::{CoreError, CoreResult};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub struct Checkpoint {
    pub upload: Option<String>,
    pub parts: HashMap<u32, (String, String)>,
    path: PathBuf,
    file: File,
}

impl Checkpoint {
    pub fn open(
        root: &Path,
        cfg: &ResolvedS3Config,
        bucket: &str,
        key: &str,
        local: &Path,
        size: u64,
        part: usize,
    ) -> CoreResult<Self> {
        let identity = serde_json::to_vec(&(
            &cfg.endpoint_host,
            cfg.port,
            cfg.use_tls,
            &cfg.credentials.access_key_id,
            bucket,
            key,
            local.as_os_str().as_encoded_bytes(),
            size,
            part,
        ))
        .map_err(|e| CoreError::Other(e.to_string()))?;
        std::fs::create_dir_all(root)?;
        let path = root.join(sha256_hex(&identity));
        let mut options = File::options();
        // Append-only Windows handles cannot truncate a stale checkpoint.
        // Lock before truncating and position the cursor ourselves.
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        file.try_lock()
            .map_err(|e| CoreError::Other(format!("S3 checkpoint busy: {e}")))?;
        let mut lines = BufReader::new(&file).lines();
        let upload = lines
            .next()
            .transpose()?
            .and_then(|l| serde_json::from_str::<String>(&l).ok());
        let mut parts = HashMap::new();
        for line in lines {
            if let Ok((i, hash, etag)) = serde_json::from_str::<(u32, String, String)>(&line?) {
                parts.insert(i, (hash, etag));
            }
        }
        if upload.is_none() {
            file.set_len(0)?;
            parts.clear();
        }
        file.seek(SeekFrom::End(0))?;
        Ok(Self {
            upload,
            parts,
            path,
            file,
        })
    }

    pub fn begin(&mut self, id: &str) -> CoreResult<()> {
        writeln!(self.file, "{}", serde_json::json!(id))?;
        self.file.sync_data()?;
        Ok(())
    }

    pub fn record(&mut self, i: u32, hash: &str, etag: &str) -> CoreResult<()> {
        writeln!(self.file, "{}", serde_json::json!([i, hash, etag]))?;
        self.file.sync_data()?;
        Ok(())
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
