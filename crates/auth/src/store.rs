//! Refresh token storage in the OS keyring. Tokens are never written to files.

use anyhow::{Result, anyhow};
use keyring::{Entry, Error};

const SERVICE: &str = "blaze";
const LEGACY_SERVICE: &str = "stlauncher";
/// Windows limits one credential to 2560 bytes, so long tokens are split.
const CHUNK: usize = 2000;
const MAX_CHUNKS: usize = 16;

#[derive(Clone, Copy)]
pub enum TokenStore {
    Keyring,
    /// Keeps nothing: the user signs in every session.
    None,
}

/// Keyring backends block, and some start their own executor, so they get a
/// plain thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || sender.send(work()));
    receiver
        .await
        .map_err(|_| anyhow!("keyring access failed"))?
}

fn entry_for(service: &str, index: usize) -> keyring::Result<Entry> {
    Entry::new(service, &format!("refresh-{index}"))
}

fn load_from(service: &str) -> Result<Option<String>> {
    let mut bytes = Vec::new();
    for index in 0..MAX_CHUNKS {
        match entry_for(service, index)?.get_secret() {
            Ok(part) => bytes.extend(part),
            Err(Error::NoEntry) => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok((!bytes.is_empty())
        .then(|| String::from_utf8(bytes))
        .transpose()?)
}

fn save_to(service: &str, token: &str) -> Result<()> {
    let mut count = 0;
    for part in token.as_bytes().chunks(CHUNK) {
        entry_for(service, count)?.set_secret(part)?;
        count += 1;
    }
    for index in count..MAX_CHUNKS {
        match entry_for(service, index)?.delete_credential() {
            Ok(()) => {}
            Err(Error::NoEntry) => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn clear_from(service: &str, start: usize) -> Result<()> {
    for index in start..MAX_CHUNKS {
        match entry_for(service, index)?.delete_credential() {
            Ok(()) => {}
            Err(Error::NoEntry) => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

impl TokenStore {
    pub async fn load(self) -> Result<Option<String>> {
        if matches!(self, Self::None) {
            return Ok(None);
        }
        blocking(|| {
            if let Some(token) = load_from(SERVICE)? {
                return Ok(Some(token));
            }
            if let Some(legacy) = load_from(LEGACY_SERVICE)? {
                let _ = save_to(SERVICE, &legacy);
                return Ok(Some(legacy));
            }
            Ok(None)
        })
        .await
    }

    pub async fn save(self, token: String) -> Result<()> {
        if matches!(self, Self::None) {
            return Ok(());
        }
        if token.len().div_ceil(CHUNK) > MAX_CHUNKS {
            return Err(anyhow!("refresh token exceeds keyring storage limit"));
        }
        blocking(move || save_to(SERVICE, &token)).await
    }

    pub async fn clear(self) -> Result<()> {
        if matches!(self, Self::None) {
            return Ok(());
        }
        blocking(|| {
            let r1 = clear_from(SERVICE, 0);
            let r2 = clear_from(LEGACY_SERVICE, 0);
            r1.and(r2)
        })
        .await
    }
}
