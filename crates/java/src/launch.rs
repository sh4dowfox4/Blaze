use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::logfmt::LogFormatter;

pub struct LaunchSpec {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Strings that are masked in every log line.
    pub secrets: Vec<String>,
}

type Sink = Arc<dyn Fn(String) + Send + Sync>;

async fn pump(stream: impl AsyncRead + Unpin, secrets: Arc<Vec<String>>, sink: Sink) {
    let mut reader = BufReader::new(stream);
    let mut formatter = LogFormatter::default();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        // The game may print in a legacy code page; never stop on bad UTF-8.
        let mut line = String::from_utf8_lossy(&buf).trim_end().to_owned();
        for secret in secrets.iter().filter(|s| !s.is_empty()) {
            line = line.replace(secret.as_str(), "***");
        }
        formatter.push(&line, &mut |l| sink(l));
    }
}

/// Runs the game until it exits or `stop` is cancelled. Returns the exit code,
/// or `None` if the process was killed by a signal or by the user.
pub async fn run(
    spec: LaunchSpec,
    sink: impl Fn(String) + Send + Sync + 'static,
    stop: CancellationToken,
) -> Result<Option<i32>> {
    let mut command = Command::new(&spec.java);
    command
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = command
        .spawn()
        .with_context(|| format!("cannot start Java at {}", spec.java.display()))?;
    let secrets = Arc::new(spec.secrets);
    let sink: Sink = Arc::new(sink);
    let out = child.stdout.take().context("no stdout")?;
    let err = child.stderr.take().context("no stderr")?;
    let out = tokio::spawn(pump(out, secrets.clone(), sink.clone()));
    let err = tokio::spawn(pump(err, secrets, sink));

    let status = tokio::select! {
        status = child.wait() => status?,
        _ = stop.cancelled() => {
            child.start_kill()?;
            child.wait().await?
        }
    };
    // A helper process can keep the pipes open, so do not wait forever.
    let _ = tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(out, err) }).await;
    Ok(if stop.is_cancelled() {
        None
    } else {
        status.code()
    })
}
