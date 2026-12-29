use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use std::borrow::Cow;

use crate::logfmt::LogFormatter;

pub struct LaunchSpec {
    pub java: PathBuf,
    pub wrapper: Vec<String>,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Strings that are masked in every log line.
    pub secrets: Vec<String>,
}

type Sink = Arc<dyn for<'a> Fn(&'a str) + Send + Sync>;

async fn pump(stream: impl AsyncRead + Unpin, secrets: Arc<[String]>, sink: Sink) {
    let mut reader = BufReader::with_capacity(16 * 1024, stream);
    let mut formatter = LogFormatter::default();
    let mut buf = Vec::with_capacity(8 * 1024);

    loop {
        buf.clear();

        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }

        // The game may print in a legacy code page; never stop on bad UTF-8.

        let decoded = String::from_utf8_lossy(&buf);
        let line = decoded.trim_end();
        let line = redact(line, &secrets);

        formatter.push(line.as_ref(), &mut |line| sink(&line));
    }
}

/// Runs the game until it exits or `stop` is cancelled. Returns the exit code,
/// or `None` if the process was killed by a signal or by the user.
pub async fn run(
    spec: LaunchSpec,
    sink: impl for<'a> Fn(&'a str) + Send + Sync + 'static,
    stop: CancellationToken,
) -> Result<Option<i32>> {
    let mut command = match spec.wrapper.split_first() {
        Some((program, rest)) => {
            let mut cmd = Command::new(program);
            cmd.args(rest).arg(&spec.java);
            cmd
        }
        None => Command::new(&spec.java),
    };
    command
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = command.spawn().with_context(|| {
        let java_exists = spec.java.exists();
        let wrapper_desc = if spec.wrapper.is_empty() {
            "none".to_owned()
        } else {
            spec.wrapper.join(" ")
        };
        let joined_args = spec.args.join(" ");
        let redacted_args = redact(&joined_args, &spec.secrets);
        let headline = if let Some((program, _)) = spec.wrapper.split_first() {
            format!(
                "cannot start runner '{program}' (Java: {})",
                spec.java.display()
            )
        } else {
            format!("cannot start Java at {}", spec.java.display())
        };
        format!(
            "{headline}\n\
             Java: {} (exists: {java_exists})\n\
             Wrapper: {wrapper_desc}\n\
             Working dir: {}\n\
             Args: {redacted_args}",
            spec.java.display(),
            spec.cwd.display(),
        )
    })?;

    let secrets: Arc<[String]> = spec
        .secrets
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .collect::<Vec<_>>()
        .into();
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

fn redact<'a>(line: &'a str, secrets: &[String]) -> Cow<'a, str> {
    if !secrets
        .iter()
        .any(|s| !s.is_empty() && line.contains(s.as_str()))
    {
        return Cow::Borrowed(line);
    }

    let mut output = String::with_capacity(line.len());
    let mut cursor = 0;

    loop {
        let next = secrets
            .iter()
            .filter(|s| !s.is_empty())
            .filter_map(|secret| {
                line[cursor..]
                    .find(secret.as_str())
                    .map(|offset| (cursor + offset, secret.as_str()))
            })
            .min_by(|(a_pos, a_secret), (b_pos, b_secret)| {
                a_pos
                    .cmp(b_pos)
                    .then_with(|| b_secret.len().cmp(&a_secret.len()))
            });

        match next {
            Some((pos, secret)) => {
                output.push_str(&line[cursor..pos]);
                output.push_str("***");
                cursor = pos + secret.len();
            }
            None => {
                output.push_str(&line[cursor..]);
                break;
            }
        }
    }

    Cow::Owned(output)
}
