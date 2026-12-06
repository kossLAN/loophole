use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, TryRecvError};
use std::thread::{self, JoinHandle};

use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;

use crate::{host, run};

#[derive(Deserialize)]
struct Object {
    id: u32,
    #[serde(rename = "type")]
    kind: String,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    #[serde(default)]
    props: Props,
}

#[derive(Default, Deserialize)]
struct Props {
    #[serde(rename = "media.class")]
    class: Option<String>,
    #[serde(rename = "client.id")]
    client_id: Option<u32>,
    #[serde(rename = "application.process.id")]
    pid: Option<i32>,
}

fn tool(env: &str, fallback: &str) -> PathBuf {
    std::env::var_os(env)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(fallback), PathBuf::from)
}

fn nodes(pw_dump: &Path, name: &str) -> Result<Vec<u32>> {
    let Some(pid) = run::running_pid(name) else {
        return Ok(Vec::new());
    };

    let out = Command::new(pw_dump)
        .output()
        .with_context(|| format!("cannot run {}", pw_dump.display()))?;
    ensure!(
        out.status.success(),
        "pw-dump: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );

    let objects: Vec<Object> = serde_json::from_slice(&out.stdout).context("pw-dump output")?;
    let clients: Vec<u32> = objects
        .iter()
        .filter(|o| o.kind == "PipeWire:Interface:Client")
        .filter(|o| o.info.as_ref().is_some_and(|i| i.props.pid == Some(pid)))
        .map(|o| o.id)
        .collect();

    if clients.is_empty() {
        return Ok(Vec::new());
    }

    Ok(objects
        .into_iter()
        .filter(|o| o.kind == "PipeWire:Interface:Node")
        .filter(|o| {
            o.info.as_ref().is_some_and(|i| {
                i.props.class.as_deref() == Some("Stream/Output/Audio")
                    && i.props.client_id.is_some_and(|id| clients.contains(&id))
            })
        })
        .map(|o| o.id)
        .collect())
}

fn set_muted(pw_dump: &Path, pw_cli: &Path, name: &str, muted: bool) -> Result<bool> {
    let ids = nodes(pw_dump, name)?;

    for &id in &ids {
        let out = Command::new(pw_cli)
            .args(["set-param", &id.to_string(), "Props"])
            .arg(format!("{{ mute: {muted} }}"))
            .output()
            .with_context(|| format!("cannot run {}", pw_cli.display()))?;
        let stderr = String::from_utf8_lossy(&out.stderr);

        // pw-cli reports errors on stderr while still exiting with status 0.
        if !out.status.success() || stderr.lines().any(|l| l.starts_with("Error:")) {
            let detail = stderr.trim();
            bail!(
                "pw-cli set-param {id}: {}",
                if detail.is_empty() {
                    out.status.to_string()
                } else {
                    detail.to_owned()
                }
            );
        }
    }

    Ok(!ids.is_empty())
}

/// Mutes a VM's PipeWire playback stream off the UI thread. Dropping it unmutes the stream.
pub struct Muter {
    name: String,
    tx: Option<mpsc::Sender<bool>>,
    worker: Option<JoinHandle<()>>,
}

impl Muter {
    pub fn spawn(name: String, muted: bool) -> Option<Self> {
        if !host::pipewire() {
            return None;
        }

        let pw_dump = tool("LOOPHOLE_PW_DUMP", "pw-dump");
        let pw_cli = tool("LOOPHOLE_PW_CLI", "pw-cli");
        let (tx, rx) = mpsc::channel::<bool>();
        let vm = name.clone();

        let worker = thread::Builder::new()
            .name("audio muter".into())
            .spawn(move || {
                let mut muted_now = None;

                while let Ok(first) = rx.recv() {
                    let mut wanted = first;
                    let mut closed = false;

                    loop {
                        match rx.try_recv() {
                            Ok(next) => wanted = next,
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => {
                                closed = true;
                                break;
                            },
                        }
                    }

                    if closed {
                        break;
                    }

                    if muted_now == Some(wanted) {
                        continue;
                    }

                    match set_muted(&pw_dump, &pw_cli, &vm, wanted) {
                        Ok(changed) => muted_now = changed.then_some(wanted),
                        Err(e) => {
                            let action = if wanted { "muting" } else { "unmuting" };
                            eprintln!("loophole: {action} {vm}: {e:#}");
                        },
                    }
                }

                if muted_now == Some(true)
                    && let Err(e) = set_muted(&pw_dump, &pw_cli, &vm, false)
                {
                    eprintln!("loophole: unmuting {vm}: {e:#}");
                }
            })
            .ok()?;

        let this = Self {
            name,
            tx: Some(tx),
            worker: Some(worker),
        };

        this.set(muted);
        Some(this)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set(&self, muted: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(muted);
        }
    }
}

impl Drop for Muter {
    fn drop(&mut self) {
        self.tx = None;

        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
