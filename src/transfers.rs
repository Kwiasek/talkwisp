//! Channel files: lists, downloads and uploads.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::{AbortHandle, JoinSet};
use tsclientlib::messages::c2s;
use tsclientlib::{ChannelId, InMessage};
use tsproto_packets::packets::OutCommand;

const AT_ONCE: usize = 3;
/// A server without a file port never answers.
const ANSWER: Duration = Duration::from_secs(30);
const STALL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub enum FileCmd {
    List { channel: u64, folder: String },
    Download { channel: u64, path: String, to: PathBuf },
    Upload { channel: u64, folder: String, from: PathBuf, replace: bool },
    NewFolder { channel: u64, folder: String, name: String },
    Delete { channel: u64, folder: String, name: String },
    /// Stops a transfer or removes a finished one from the list.
    Drop(u16),
}

impl FileCmd {
    pub fn channel(&self) -> Option<u64> {
        match self {
            Self::List { channel, .. }
            | Self::Download { channel, .. }
            | Self::Upload { channel, .. }
            | Self::NewFolder { channel, .. }
            | Self::Delete { channel, .. } => Some(*channel),
            Self::Drop(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileView {
    pub name: String,
    pub size: u64,
    pub changed: String,
    pub folder: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Waiting,
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransferView {
    pub id: u16,
    pub name: String,
    pub upload: bool,
    pub done: u64,
    pub total: u64,
    pub stage: Stage,
}

/// Joins a folder and a name; folders start with `/`.
pub fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

pub fn parent(folder: &str) -> String {
    match folder.trim_end_matches('/').rsplit_once('/') {
        Some((up, _)) if !up.is_empty() => up.into(),
        _ => "/".into(),
    }
}

/// A name from the server made safe for the disk.
pub fn local_name(name: &str) -> String {
    let bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    let clean: String = name.chars().map(|c| if bad(c) { '_' } else { c }).collect();
    let clean = clean.trim_matches(|c| c == '.' || c == ' ');
    if clean.is_empty() { "file".into() } else { clean.into() }
}

pub fn size_text(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "kB", "MB", "GB"] {
        if n < 1000.0 {
            return if unit == "B" || n >= 100.0 { format!("{n:.0} {unit}") } else { format!("{n:.1} {unit}") };
        }
        n /= 1000.0;
    }
    format!("{n:.1} TB")
}

/// Adds the entries of one message; the server may split a long list into several.
pub fn add(list: &mut Vec<FileView>, msg: &InMessage, wanted: (u64, &str)) {
    let InMessage::FileList(files) = msg else { return };
    let mut files = files.iter().peekable();
    // Only the first entry reliably names the folder.
    if files.peek().is_none_or(|f| (f.channel_id.0, f.path.trim_end_matches('/')) != (wanted.0, wanted.1.trim_end_matches('/'))) {
        return;
    }
    list.extend(files.map(|f| FileView {
        name: f.name.clone(),
        size: f.size,
        changed: crate::bans::moment(f.date_time),
        folder: !f.is_file,
    }));
}

pub fn sort(list: &mut [FileView]) {
    list.sort_by_cached_key(|f| (!f.folder, f.name.to_lowercase()));
}

fn encode(password: &Option<String>) -> String {
    password.as_ref().map(|p| tsproto_types::crypto::encode_password(p.as_bytes())).unwrap_or_default()
}

pub fn list(channel: u64, folder: &str, password: &Option<String>) -> OutCommand {
    let pass = encode(password);
    c2s::OutFileListRequestMessage::new(&mut std::iter::once(c2s::OutFileListRequestPart {
        channel_id: ChannelId(channel),
        channel_password: pass.into(),
        path: folder.into(),
    }))
}

pub fn new_folder(channel: u64, path: &str, password: &Option<String>) -> OutCommand {
    c2s::OutCreateDirectoryMessage::new(&mut std::iter::once(c2s::OutCreateDirectoryPart {
        channel_id: ChannelId(channel),
        channel_password: encode(password).into(),
        directory_name: path.into(),
    }))
}

pub fn delete(channel: u64, path: &str, password: &Option<String>) -> OutCommand {
    c2s::OutDeleteFileMessage::new(&mut std::iter::once(c2s::OutDeleteFilePart {
        channel_id: ChannelId(channel),
        channel_password: encode(password).into(),
        name: path.into(),
    }))
}

struct Job {
    view: TransferView,
    channel: u64,
    /// Full path on the server.
    path: String,
    local: PathBuf,
    password: Option<String>,
    replace: bool,
    progress: Arc<AtomicU64>,
    asked: Option<Instant>,
    task: Option<AbortHandle>,
}

/// Downloads and uploads, a few at a time. Dropping this stops all of them.
#[derive(Default)]
pub struct Transfers {
    jobs: Vec<Job>,
    count: u16,
    pub tasks: JoinSet<(u16, Result<()>)>,
}

impl Transfers {
    fn job(&mut self, id: u16) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.view.id == id)
    }

    fn add(&mut self, name: String, total: u64, upload: bool, channel: u64, path: String, local: PathBuf, password: Option<String>, replace: bool) {
        // The library numbers its own transfers (pictures) from the bottom.
        self.count = (self.count + 1) % 0x7fff;
        let id = 0x8000 + self.count;
        self.jobs.push(Job {
            view: TransferView { id, name, upload, done: 0, total, stage: Stage::Waiting },
            channel, path, local, password, replace,
            progress: Arc::default(),
            asked: None,
            task: None,
        });
    }

    pub fn download(&mut self, channel: u64, path: String, to: PathBuf, password: Option<String>) {
        let name = path.rsplit('/').next().unwrap_or_default().to_string();
        self.add(name, 0, false, channel, path, to, password, false);
    }

    pub fn upload(&mut self, channel: u64, folder: &str, from: PathBuf, password: Option<String>, replace: bool) -> Result<()> {
        let name = from.file_name().context("no file name")?.to_string_lossy().into_owned();
        let info = std::fs::metadata(&from)?;
        if !info.is_file() {
            bail!(trf!("“{name}” is not a file", name));
        }
        if info.len() == 0 {
            bail!(trf!("“{name}” is empty", name));
        }
        self.add(name.clone(), info.len(), true, channel, join(folder, &name), from, password, replace);
        Ok(())
    }

    /// Commands to send now, with the numbers of their transfers.
    pub fn start(&mut self) -> Vec<(u16, OutCommand)> {
        for j in &mut self.jobs {
            if j.view.stage == Stage::Waiting && j.asked.is_some_and(|t| t.elapsed() > ANSWER) {
                j.view.stage = Stage::Failed(tr!("The server did not open a connection for the file").into());
            }
        }
        let open = |j: &&mut Job| j.view.stage == Stage::Waiting && j.asked.is_none();
        let busy = self.jobs.iter().filter(|j| match j.view.stage {
            Stage::Waiting => j.asked.is_some(),
            Stage::Running => true,
            _ => false,
        });
        let free = AT_ONCE.saturating_sub(busy.count());
        self.jobs
            .iter_mut()
            .filter(open)
            .take(free)
            .map(|j| {
                j.asked = Some(Instant::now());
                let pass = encode(&j.password);
                let id = j.view.id;
                let packet = if j.view.upload {
                    c2s::OutInitUploadMessage::new(&mut std::iter::once(c2s::OutInitUploadPart {
                        client_filetransfer_id: id,
                        name: j.path.as_str().into(),
                        channel_id: ChannelId(j.channel),
                        channel_password: pass.into(),
                        overwrite: j.replace,
                        resume: false,
                        size: j.view.total,
                        protocol: 1,
                    }))
                } else {
                    c2s::OutInitDownloadMessage::new(&mut std::iter::once(c2s::OutInitDownloadPart {
                        client_filetransfer_id: id,
                        name: j.path.as_str().into(),
                        channel_id: ChannelId(j.channel),
                        channel_password: pass.into(),
                        seek_position: 0,
                        protocol: 1,
                    }))
                };
                (id, packet)
            })
            .collect()
    }

    /// The server opened a connection. `number` is the size of a download or the start of an upload.
    pub fn connected(&mut self, id: u16, number: u64, stream: TcpStream) {
        let Some(j) = self.jobs.iter_mut().find(|j| j.view.id == id && j.view.stage == Stage::Waiting) else { return };
        j.view.stage = Stage::Running;
        let (local, progress) = (j.local.clone(), j.progress.clone());
        j.task = Some(if j.view.upload {
            let total = j.view.total;
            self.tasks.spawn(async move { (id, send(&local, number, total, stream, &progress).await) })
        } else {
            j.view.total = number;
            self.tasks.spawn(async move { (id, receive(&local, number, stream, &progress).await) })
        });
    }

    pub fn failed(&mut self, id: u16, error: String) {
        if let Some(j) = self.job(id) {
            if let Some(t) = j.task.take() {
                t.abort();
            }
            if j.view.stage != Stage::Done {
                j.view.stage = Stage::Failed(error);
            }
        }
    }

    /// Returns the channel and folder that got a new file.
    pub fn finished(&mut self, id: u16, result: Result<()>) -> Option<(u64, String)> {
        let j = self.job(id).filter(|j| j.view.stage == Stage::Running)?;
        j.task = None;
        match result {
            Ok(()) => {
                j.view.stage = Stage::Done;
                j.view.upload.then(|| (j.channel, parent(&j.path)))
            }
            Err(e) => {
                j.view.stage = Stage::Failed(format!("{e:#}"));
                None
            }
        }
    }

    pub fn drop_job(&mut self, id: u16) {
        if let Some(i) = self.jobs.iter().position(|j| j.view.id == id) {
            if let Some(t) = self.jobs.remove(i).task {
                t.abort();
            }
        }
    }

    /// The connection broke: transfers the server has not opened yet will never start.
    pub fn interrupted(&mut self) {
        for j in &mut self.jobs {
            if j.view.stage == Stage::Waiting {
                j.asked = None;
            }
        }
    }

    pub fn view(&self) -> Vec<TransferView> {
        let now = |j: &Job| TransferView { done: j.progress.load(Relaxed), ..j.view.clone() };
        self.jobs.iter().map(now).collect()
    }
}

/// An unfinished file, removed unless the download completes.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn receive(to: &Path, size: u64, mut stream: TcpStream, progress: &AtomicU64) -> Result<()> {
    let mut name = to.file_name().context("no file name")?.to_os_string();
    name.push(".talkwisp-part");
    let mut file = File::create(to.with_file_name(&name)).await?;
    let partial = Partial(to.with_file_name(name));
    let mut buf = vec![0; 64 * 1024];
    let mut left = size;
    while left > 0 {
        let want = buf.len().min(left as usize);
        let n = tokio::time::timeout(STALL, stream.read(&mut buf[..want])).await??;
        if n == 0 {
            bail!(tr!("The connection was closed"));
        }
        file.write_all(&buf[..n]).await?;
        left -= n as u64;
        progress.store(size - left, Relaxed);
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&partial.0, to).await?;
    Ok(())
}

async fn send(from: &Path, start: u64, size: u64, mut stream: TcpStream, progress: &AtomicU64) -> Result<()> {
    let mut file = File::open(from).await?;
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut buf = vec![0; 64 * 1024];
    let mut at = start;
    while at < size {
        let want = buf.len().min((size - at) as usize);
        let n = file.read(&mut buf[..want]).await?;
        if n == 0 {
            bail!(tr!("The file changed while it was being sent"));
        }
        tokio::time::timeout(STALL, stream.write_all(&buf[..n])).await??;
        at += n as u64;
        progress.store(at, Relaxed);
    }
    stream.flush().await?;
    // The server closes the connection once it has the whole file.
    let _ = tokio::time::timeout(STALL, stream.read(&mut [0; 16])).await;
    Ok(())
}

/// Whether everything is finished, and how much of the known sizes is done.
pub fn total(list: &[TransferView]) -> (usize, u64) {
    let active: Vec<_> = list.iter().filter(|t| matches!(t.stage, Stage::Waiting | Stage::Running)).collect();
    let (done, all) = active.iter().fold((0, 0), |(d, a), t| (d + t.done, a + t.total));
    (active.len(), if all == 0 { 0 } else { done * 100 / all })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

    #[test]
    fn paths_names_and_sizes() {
        assert_eq!(join("/", "a.txt"), "/a.txt");
        assert_eq!(join("/x/y", "a"), "/x/y/a");
        assert_eq!((parent("/x/y").as_str(), parent("/x").as_str(), parent("/").as_str()), ("/x", "/", "/"));
        assert_eq!(local_name(r"..\..\evil:/name?.exe "), "_.._evil__name_.exe");
        assert_eq!(local_name(".."), "file");
        assert_eq!((size_text(999), size_text(1500), size_text(250_000_000)), ("999 B".into(), "1.5 kB".into(), "250 MB".into()));
    }

    #[test]
    fn lists_are_read_and_sorted() {
        let text = r"notifyfilelist cid=4 path=\/ name=zebra.txt size=11984 datetime=1539276009 type=1|name=alpha size=0 datetime=1539276009 type=0|name=B\sside.mp3 size=5 datetime=1539276009 type=1";
        let h = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
        let msg = InMessage::new(&h.header(), text.as_bytes()).unwrap();
        let mut list = Vec::new();
        add(&mut list, &msg, (4, "/other"));
        assert!(list.is_empty());
        add(&mut list, &msg, (4, "/"));
        sort(&mut list);
        let short: Vec<_> = list.iter().map(|f| (f.name.as_str(), f.size, f.folder)).collect();
        assert_eq!(short, [("alpha", 0, true), ("B side.mp3", 5, false), ("zebra.txt", 11984, false)]);
    }

    async fn pair() -> (TcpStream, TcpStream) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        (a, l.accept().await.unwrap().0)
    }

    #[tokio::test]
    async fn files_travel_both_ways_and_failures_leave_nothing() {
        let dir = std::env::temp_dir().join(format!("talkwisp-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let (from, to) = (dir.join("from.bin"), dir.join("to.bin"));
        std::fs::write(&from, &data).unwrap();

        let mut t = Transfers::default();
        t.upload(4, "/x", from, None, false).unwrap();
        t.download(4, "/x/from.bin".into(), to.clone(), None);
        t.download(4, "/x/cut.bin".into(), dir.join("cut.bin"), None);
        t.download(4, "/x/late.bin".into(), dir.join("late.bin"), None);
        let ids: Vec<u16> = t.start().into_iter().map(|s| s.0).collect();
        assert_eq!(ids.len(), AT_ONCE);
        assert!(t.start().is_empty(), "nothing is asked for twice");

        let (ours, mut server) = pair().await;
        t.connected(ids[0], 0, ours);
        let mut got = vec![0; data.len()];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, data);
        drop(server);
        let (id, r) = t.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(t.finished(id, r), Some((4, "/x".into())));

        let (ours, mut server) = pair().await;
        t.connected(ids[1], data.len() as u64, ours);
        server.write_all(&data).await.unwrap();
        let (id, r) = t.tasks.join_next().await.unwrap().unwrap();
        assert_eq!(t.finished(id, r), None);
        assert_eq!(std::fs::read(&to).unwrap(), data);

        let (ours, mut server) = pair().await;
        t.connected(ids[2], 1000, ours);
        server.write_all(&data[..500]).await.unwrap();
        drop(server);
        let (id, r) = t.tasks.join_next().await.unwrap().unwrap();
        t.finished(id, r);
        let v = t.view();
        assert_eq!((&v[0].stage, &v[1].stage, v[1].done), (&Stage::Done, &Stage::Done, data.len() as u64));
        assert!(matches!(v[2].stage, Stage::Failed(_)));
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["from.bin", "to.bin"]);
        assert_eq!(t.start().len(), 1, "the fourth one gets its turn");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
