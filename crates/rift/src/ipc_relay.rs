use crate::{
    framing,
    ipc::{CONNECTION_DRAIN_TIMEOUT, CONNECTION_TIMEOUT},
    report::write_request,
};
use anyhow::{Context, Result, ensure};
use rift_core::protocol::{MAX_CONTROL_FRAME, ReportRequest, ReportResponse};
use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, Mode, OFlags},
};
use serde::de::DeserializeOwned;
use std::{
    fs::{self, DirBuilder},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const REQUESTS: &str = "requests";
pub const REPLIES: &str = "replies";
const CHECK_INTERVAL: Duration = Duration::from_millis(30);
const MAX_TRANSFERS: usize = 8;

/// Linux Codex tools cannot connect to host Unix sockets. A sandboxed client
/// publishes a complete file, then this relay forwards its framed bytes to the
/// session's private Unix socket and publishes the controller's reply.
pub struct Relay {
    root: PathBuf,
    inbox: OwnedFd,
    socket: PathBuf,
    max_bytes: u64,
}

impl Relay {
    pub fn create(root: PathBuf, socket: PathBuf, disk_bytes: u64) -> Result<Self> {
        for path in [&root, &root.join(REQUESTS), &root.join(REPLIES)] {
            DirBuilder::new().mode(0o700).create(path)?;
        }
        let inbox = rustix::fs::open(
            root.join(REQUESTS),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        Ok(Self {
            root,
            inbox,
            socket,
            max_bytes: disk_bytes.saturating_add(MAX_CONTROL_FRAME as u64 + 4),
        })
    }

    pub async fn serve(self, cancel: CancellationToken) {
        let mut transfers = JoinSet::new();
        let mut timer = tokio::time::interval(CHECK_INTERVAL);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = transfers.join_next(), if !transfers.is_empty() => {},
                _ = timer.tick(), if transfers.len() < MAX_TRANSFERS => {
                    if let Err(error) = self.receive(&mut transfers).await {
                        eprintln!("report relay: {error:#}");
                        break;
                    }
                }
            }
        }
        let drain = async { while transfers.join_next().await.is_some() {} };
        if tokio::time::timeout(CONNECTION_DRAIN_TIMEOUT, drain)
            .await
            .is_err()
        {
            transfers.shutdown().await;
        }
    }

    async fn receive(&self, transfers: &mut JoinSet<()>) -> Result<()> {
        let mut entries = tokio::fs::read_dir(self.root.join(REQUESTS)).await?;
        for _ in 0..MAX_TRANSFERS * 8 {
            if transfers.len() == MAX_TRANSFERS {
                break;
            }
            let Some(entry) = entries.next_entry().await? else {
                break;
            };
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if path
                .extension()
                .is_none_or(|extension| extension != "request")
                || Uuid::parse_str(id).is_err()
                || !entry.file_type().await.is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            let name = entry.file_name();
            let descriptor = rustix::fs::openat(
                &self.inbox,
                &name,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                Mode::empty(),
            );
            // The producer can remove or replace its own file. Only an opened,
            // regular, non-symlink request is forwarded, at most once.
            let Ok(descriptor) = descriptor else { continue };
            if rustix::fs::unlinkat(&self.inbox, &name, AtFlags::empty()).is_err() {
                continue;
            }
            let request = fs::File::from(descriptor);
            let response = self.root.join(REPLIES).join(format!("{id}.reply"));
            let socket = self.socket.clone();
            let max_bytes = self.max_bytes;
            let id = id.to_owned();
            transfers.spawn(async move {
                let result =
                    tokio::time::timeout(CONNECTION_TIMEOUT, forward(request, &socket, max_bytes))
                        .await;
                let reply = match result {
                    Ok(Ok(reply)) => reply,
                    result => serde_json::to_value(ReportResponse {
                        request_id: id,
                        claim_id: None,
                        accepted: false,
                        trust: None,
                        effective_dual_bound: None,
                        verification_error: None,
                        detail: Some(match result {
                            Ok(Err(error)) => format!("report relay: {error:#}"),
                            Err(_) => "report relay timed out".into(),
                            Ok(Ok(_)) => unreachable!(),
                        }),
                    })
                    .expect("serialize relay rejection"),
                };
                if let Err(error) = publish_reply(&response, &reply).await {
                    eprintln!("publish report reply: {error:#}");
                }
            });
        }
        Ok(())
    }
}

async fn forward(request: fs::File, endpoint: &Path, limit: u64) -> Result<serde_json::Value> {
    let metadata = request.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "invalid report file size or type"
    );
    let mut socket = UnixStream::connect(endpoint).await?;
    tokio::io::copy(
        &mut File::from_std(request).take(metadata.len()),
        &mut socket,
    )
    .await?;
    socket.shutdown().await?;
    framing::read(&mut socket)
        .await?
        .context("controller closed without a reply")
}

async fn publish_reply(path: &Path, reply: &serde_json::Value) -> Result<()> {
    let file = tempfile::NamedTempFile::new_in(path.parent().context("missing reply directory")?)?;
    let mut output = File::from_std(file.reopen()?);
    framing::write(&mut output, reply).await?;
    drop(output);
    file.persist_noclobber(path)?;
    Ok(())
}

pub async fn exchange<T: DeserializeOwned>(
    root: &Path,
    request: &ReportRequest,
    artifact: Option<(File, u64)>,
) -> Result<T> {
    let inbox = root.join(REQUESTS);
    let file = tempfile::NamedTempFile::new_in(&inbox)?;
    let mut output = File::from_std(file.reopen()?);
    write_request(&mut output, request, artifact).await?;
    drop(output);
    file.persist_noclobber(inbox.join(format!("{}.request", request.request_id)))?;
    let path = root
        .join(REPLIES)
        .join(format!("{}.reply", request.request_id));
    tokio::time::timeout(CONNECTION_TIMEOUT, async {
        loop {
            match File::open(&path).await {
                Ok(mut file) => {
                    return framing::read(&mut file)
                        .await?
                        .context("empty report reply");
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    })
    .await
    .context("waiting for the controller's report reply timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use rift_core::{
        ModelId,
        protocol::{PROTOCOL_VERSION, ReportOperation},
    };
    use std::os::unix::fs::symlink;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn relay_transfers_artifacts_and_skips_symlinks() -> Result<()> {
        let temp = tempfile::tempdir_in("/tmp")?;
        let socket = temp.path().join("controller.sock");
        let listener = UnixListener::bind(&socket)?;
        let mailbox = temp.path().join("mailbox");
        let relay = Relay::create(mailbox.clone(), socket, 1024)?;
        let cancel = CancellationToken::new();
        let _stop = cancel.clone().drop_guard();
        let server = tokio::spawn(relay.serve(cancel.clone()));
        let private = temp.path().join("private");
        fs::write(&private, b"private fixture")?;
        let link = mailbox
            .join(REQUESTS)
            .join(format!("{}.request", Uuid::new_v4()));
        symlink(&private, &link)?;
        let artifact = temp.path().join("artifact");
        fs::write(&artifact, b"test solution")?;
        let request = ReportRequest {
            protocol_version: PROTOCOL_VERSION,
            request_id: Uuid::new_v4().to_string(),
            model_id: ModelId::of(b"test instance"),
            operation: ReportOperation::PrimalSolution { solution_bytes: 13 },
        };
        let answer = async {
            let (mut connection, _) = listener.accept().await?;
            let arrived: ReportRequest = framing::read(&mut connection)
                .await?
                .context("missing request")?;
            assert_eq!(arrived.request_id, request.request_id);
            let mut artifact = Vec::new();
            connection.read_to_end(&mut artifact).await?;
            assert_eq!(artifact, b"test solution");
            framing::write(&mut connection, &"verified").await?;
            Ok::<_, anyhow::Error>(())
        };
        let file = File::open(&artifact).await?;
        let (reply, ()) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::try_join!(
                exchange::<String>(&mailbox, &request, Some((file, 13))),
                answer
            )
        })
        .await??;
        assert_eq!(reply, "verified");
        assert!(link.is_symlink());
        cancel.cancel();
        server.await?;
        Ok(())
    }
}
