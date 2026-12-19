// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use librqbit::api::TorrentIdOrHash;
use librqbit::dht::DhtPersistenceConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode, ListenerOptions, Magnet, ManagedTorrent, Session,
    SessionOptions, SessionPersistenceConfig, TorrentStatsState,
};
use tokio::sync::{Notify, OnceCell};
use url::Url;

#[derive(Clone, Debug, PartialEq)]
pub enum TorrentState {
    Metadata,
    Checking,
    Downloading,
    Seeding,
    Paused,
    Finished,
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TorrentFile {
    pub path: PathBuf,
    pub size: u64,
    pub downloaded: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TorrentStatus {
    pub id: u64,
    pub name: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub peers: u32,
    pub state: TorrentState,
    pub path: PathBuf,
    pub files: Vec<TorrentFile>,
}

impl TorrentStatus {
    pub fn fraction(&self) -> Option<f32> {
        (self.total_bytes > 0).then(|| (self.downloaded_bytes as f32 / self.total_bytes as f32).clamp(0.0, 1.0))
    }
}

type SessionCell = Arc<OnceCell<Result<Arc<Session>, String>>>;

struct Engine {
    runtime: tokio::runtime::Runtime,
    session: SessionCell,
    refresh: Arc<Notify>,
}

struct Shared {
    enabled: bool,
    seed_after_finish: bool,
    limits: (Option<u64>, Option<u64>),
    engine: Option<Engine>,
    stopping: Option<std::thread::JoinHandle<()>>,
    pending: Vec<TorrentStatus>,
    tasks: BTreeMap<u64, tokio::task::AbortHandle>,
    statuses: Vec<TorrentStatus>,
    keep_seeding: BTreeSet<u64>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    enabled: false,
    seed_after_finish: false,
    limits: (None, None),
    engine: None,
    stopping: None,
    pending: Vec::new(),
    tasks: BTreeMap::new(),
    statuses: Vec::new(),
    keep_seeding: BTreeSet::new(),
});
static NEXT: AtomicU64 = AtomicU64::new(0);
static WAKE: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

const OFF: &str = "BitTorrent is turned off in Settings";

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wake() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

pub fn init(wake: Arc<dyn Fn() + Send + Sync>) {
    let _ = WAKE.set(wake);
}

pub fn state_dir() -> Option<PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("torrents"))
}

fn local_only() -> bool {
    std::env::var_os("MIMIR_TORRENT_LOCAL").is_some_and(|value| !value.is_empty() && value != "0")
}

fn listen_port() -> u16 {
    std::env::var("MIMIR_TORRENT_PORT").ok().and_then(|value| value.parse().ok()).unwrap_or(0)
}

fn saved_ids(dir: &Path) -> Vec<u64> {
    let Ok(text) = std::fs::read_to_string(dir.join("session.json")) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    value
        .get("torrents")
        .and_then(|torrents| torrents.as_object())
        .map(|torrents| torrents.keys().filter_map(|key| key.parse().ok()).collect())
        .unwrap_or_default()
}

fn next_id() -> u64 {
    if NEXT.load(Ordering::SeqCst) == 0 {
        let first = state_dir().map(|dir| saved_ids(&dir)).unwrap_or_default().into_iter().max().map_or(1, |max| max + 1);
        let _ = NEXT.compare_exchange(0, first.max(1), Ordering::SeqCst, Ordering::SeqCst);
    }
    NEXT.fetch_add(1, Ordering::SeqCst)
}

pub fn enabled() -> bool {
    shared().enabled
}

pub fn set_enabled(on: bool) {
    let mut shared = shared();
    if shared.enabled == on {
        return;
    }
    shared.enabled = on;
    if on {
        let saved = state_dir().is_some_and(|dir| !saved_ids(&dir).is_empty());
        if saved {
            let _ = ensure_engine(&mut shared);
        }
    } else {
        for (_, task) in std::mem::take(&mut shared.tasks) {
            task.abort();
        }
        shared.pending.clear();
        shared.statuses.clear();
        shared.keep_seeding.clear();
        if let Some(engine) = shared.engine.take() {
            let previous = shared.stopping.take();
            shared.stopping = Some(std::thread::spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                stop_engine(engine, Duration::from_secs(2));
            }));
        }
    }
    drop(shared);
    wake();
}

pub fn seed_after_finish() -> bool {
    shared().seed_after_finish
}

pub fn set_seed_after_finish(seed: bool) {
    let mut shared = shared();
    shared.seed_after_finish = seed;
    if let Some(engine) = &shared.engine {
        engine.refresh.notify_one();
    }
}

fn limit(bytes: Option<u64>) -> Option<NonZeroU32> {
    bytes.and_then(|bytes| NonZeroU32::new(bytes.min(u32::MAX as u64) as u32))
}

pub fn set_limits(download_bytes_per_sec: Option<u64>, upload_bytes_per_sec: Option<u64>) {
    let mut shared = shared();
    shared.limits = (download_bytes_per_sec, upload_bytes_per_sec);
    if let Some(Ok(session)) = shared.engine.as_ref().and_then(|engine| engine.session.get()) {
        session.ratelimits.set_download_bps(limit(download_bytes_per_sec));
        session.ratelimits.set_upload_bps(limit(upload_bytes_per_sec));
    }
}

fn ensure_engine(shared: &mut Shared) -> Result<(), String> {
    if shared.engine.is_some() {
        return Ok(());
    }
    let dir = state_dir().ok_or("no folder for torrent data was found")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mimir-torrent")
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let session: SessionCell = Arc::new(OnceCell::new());
    let refresh = Arc::new(Notify::new());
    let stopping = shared.stopping.take();
    let limits = shared.limits;
    let cell = session.clone();
    let notify = refresh.clone();
    runtime.spawn(async move {
        if let Some(stopping) = stopping {
            let _ = tokio::task::spawn_blocking(move || stopping.join()).await;
        }
        let started = cell.get_or_init(|| start_session(dir, limits)).await.clone();
        match started {
            Ok(session) => watch(session, notify).await,
            Err(error) => {
                let mut shared = self::shared();
                for status in shared.pending.iter_mut() {
                    status.state = TorrentState::Error(error.clone());
                }
                drop(shared);
                wake();
            },
        }
    });
    shared.engine = Some(Engine { runtime, session, refresh });
    Ok(())
}

async fn start_session(dir: PathBuf, limits: (Option<u64>, Option<u64>)) -> Result<Arc<Session>, String> {
    std::fs::create_dir_all(&dir).map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let local = local_only();
    let port = listen_port();
    let listen_addr: SocketAddr = if local { (Ipv4Addr::LOCALHOST, port).into() } else { (Ipv6Addr::UNSPECIFIED, port).into() };
    let options = SessionOptions {
        dht: (!local).then(|| DhtSessionConfig {
            persistence: Some(DhtPersistenceConfig { dump_interval: None, config_filename: Some(dir.join("dht.json")) }),
            ..Default::default()
        }),
        disable_trackers: local,
        disable_local_service_discovery: local,
        ipv4_only: local,
        fastresume: true,
        persistence: Some(SessionPersistenceConfig::Json { folder: Some(dir.clone()) }),
        listen: Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr,
            enable_upnp_port_forwarding: false,
            ipv4_only: local,
            ..Default::default()
        }),
        ratelimits: librqbit::limits::LimitsConfig { download_bps: limit(limits.0), upload_bps: limit(limits.1) },
        client_name_and_version: Some(format!("Mimir {}", env!("CARGO_PKG_VERSION"))),
        runtime_worker_threads: Some(4),
        ..Default::default()
    };
    Session::new_with_opts(dir, options).await.map_err(|error| format!("{error:#}"))
}

fn stop_engine(engine: Engine, wait: Duration) {
    if let Some(Ok(session)) = engine.session.get() {
        session.cancellation_token().cancel();
    }
    engine.runtime.shutdown_timeout(wait);
}

pub fn shutdown() {
    let mut shared = shared();
    shared.enabled = false;
    for (_, task) in std::mem::take(&mut shared.tasks) {
        task.abort();
    }
    let engine = shared.engine.take();
    let stopping = shared.stopping.take();
    drop(shared);
    if let Some(engine) = engine {
        stop_engine(engine, Duration::from_millis(250));
    }
    if let Some(stopping) = stopping {
        for _ in 0..25 {
            if stopping.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

async fn watch(session: Arc<Session>, refresh: Arc<Notify>) {
    loop {
        let statuses = session.with_torrents(|torrents| torrents.map(|(id, handle)| status(id as u64, handle)).collect::<Vec<_>>());
        let seed = seed_after_finish();
        let keep = shared().keep_seeding.clone();
        for status in &statuses {
            if !seed && status.state == TorrentState::Seeding && !keep.contains(&status.id) {
                if let Some(handle) = session.get(TorrentIdOrHash::Id(status.id as usize)) {
                    let _ = session.pause(&handle).await;
                    refresh.notify_one();
                }
            }
        }
        let changed = {
            let mut shared = shared();
            if shared.engine.is_none() {
                return;
            }
            let ids: HashSet<u64> = statuses.iter().map(|status| status.id).collect();
            let before = shared.pending.len();
            shared.pending.retain(|status| !ids.contains(&status.id));
            let changed = shared.statuses != statuses || shared.pending.len() != before;
            shared.statuses = statuses;
            changed
        };
        if changed {
            wake();
        }
        let _ = tokio::time::timeout(Duration::from_millis(500), refresh.notified()).await;
    }
}

fn status(id: u64, handle: &Arc<ManagedTorrent>) -> TorrentStatus {
    let stats = handle.stats();
    let folder = handle.output_folder().to_path_buf();
    let files: Vec<(PathBuf, u64, bool)> = handle
        .with_metadata(|metadata| metadata.file_infos.iter().map(|file| (file.relative_filename.clone(), file.len, file.attrs.padding)).collect())
        .unwrap_or_default();
    let files: Vec<TorrentFile> = files
        .into_iter()
        .enumerate()
        .filter(|(_, (_, _, padding))| !padding)
        .map(|(index, (path, size, _))| TorrentFile { path, size, downloaded: stats.file_progress.get(index).copied().unwrap_or(0) })
        .collect();
    let path = match files.as_slice() {
        [single] => folder.join(&single.path),
        _ => folder,
    };
    let name = handle.name().unwrap_or_else(|| format!("{:?}", handle.info_hash()));
    let state = match stats.state {
        TorrentStatsState::Initializing { .. } => TorrentState::Checking,
        TorrentStatsState::Paused if stats.finished => TorrentState::Finished,
        TorrentStatsState::Paused => TorrentState::Paused,
        TorrentStatsState::Live if stats.finished => TorrentState::Seeding,
        TorrentStatsState::Live => TorrentState::Downloading,
        TorrentStatsState::Error => TorrentState::Error(stats.error.clone().unwrap_or_else(|| "unknown error".into())),
    };
    let (download_speed, upload_speed, peers) = stats
        .live
        .as_ref()
        .map(|live| {
            (
                (live.download_speed.mbps * 1048576.0) as u64,
                (live.upload_speed.mbps * 1048576.0) as u64,
                live.snapshot.peer_stats.live,
            )
        })
        .unwrap_or((0, 0, 0));
    TorrentStatus {
        id,
        name,
        total_bytes: stats.total_bytes,
        downloaded_bytes: stats.progress_bytes,
        uploaded_bytes: stats.uploaded_bytes,
        download_speed,
        upload_speed,
        peers,
        state,
        path,
        files,
    }
}

pub fn list() -> Vec<TorrentStatus> {
    let shared = shared();
    let mut all = shared.statuses.clone();
    all.extend(shared.pending.iter().filter(|pending| !shared.statuses.iter().any(|status| status.id == pending.id)).cloned());
    all.sort_by_key(|status| status.id);
    all
}

enum Source {
    Bytes(Vec<u8>),
    Link(String),
}

pub fn add_file(path: &Path, folder: &Path) -> Result<u64, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let torrent = librqbit::torrent_from_bytes(&bytes).map_err(|error| format!("not a valid torrent file: {error}"))?;
    let name = torrent
        .info
        .data
        .name
        .as_ref()
        .map(|name| String::from_utf8_lossy(name.as_ref()).into_owned())
        .unwrap_or_else(|| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default());
    add(Source::Bytes(bytes), name, folder, Vec::new(), Vec::new(), TorrentState::Checking)
}

pub fn add_magnet(uri: &str, folder: &Path) -> Result<u64, String> {
    let magnet = Magnet::parse(uri).map_err(|error| format!("not a valid magnet link: {error:#}"))?;
    let hash = magnet.as_id20().ok_or("this magnet link has no BitTorrent v1 info hash")?;
    let name = magnet.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| format!("{hash:?}"));
    let peers: Vec<SocketAddr> = Url::parse(uri)
        .map(|url| url.query_pairs().filter(|(key, _)| key == "x.pe").filter_map(|(_, value)| value.parse().ok()).collect())
        .unwrap_or_default();
    add(Source::Link(uri.to_string()), name, folder, peers, magnet.trackers.clone(), TorrentState::Metadata)
}

pub fn add_url(url: &Url, folder: &Path) -> Result<u64, String> {
    match url.scheme() {
        "magnet" => add_magnet(url.as_str(), folder),
        "file" => add_file(&url.to_file_path().map_err(|_| "not a local file")?, folder),
        "http" | "https" => {
            let name = url
                .path_segments()
                .and_then(|mut segments| segments.next_back())
                .filter(|last| !last.is_empty())
                .map(|last| percent_encoding::percent_decode_str(last).decode_utf8_lossy().trim_end_matches(".torrent").to_string())
                .unwrap_or_else(|| url.to_string());
            add(Source::Link(url.to_string()), name, folder, Vec::new(), Vec::new(), TorrentState::Metadata)
        },
        other => Err(format!("{other}: links can't be opened as torrents")),
    }
}

fn add(source: Source, name: String, folder: &Path, peers: Vec<SocketAddr>, trackers: Vec<String>, state: TorrentState) -> Result<u64, String> {
    let mut shared = shared();
    if !shared.enabled {
        return Err(OFF.into());
    }
    ensure_engine(&mut shared)?;
    let id = next_id();
    shared.pending.push(TorrentStatus {
        id,
        name,
        total_bytes: 0,
        downloaded_bytes: 0,
        uploaded_bytes: 0,
        download_speed: 0,
        upload_speed: 0,
        peers: 0,
        state,
        path: folder.to_path_buf(),
        files: Vec::new(),
    });
    let Some(engine) = shared.engine.as_ref() else {
        return Err(OFF.into());
    };
    let cell = engine.session.clone();
    let refresh = engine.refresh.clone();
    let folder = folder.to_path_buf();
    let task = engine.runtime.spawn(async move {
        let result = add_async(cell, id, source, folder, peers, trackers).await;
        let mut shared = self::shared();
        shared.tasks.remove(&id);
        if let Err(error) = result {
            if let Some(pending) = shared.pending.iter_mut().find(|pending| pending.id == id) {
                pending.state = TorrentState::Error(error);
            }
        }
        drop(shared);
        refresh.notify_one();
        wake();
    });
    shared.tasks.insert(id, task.abort_handle());
    drop(shared);
    wake();
    Ok(id)
}

async fn session_of(cell: &SessionCell) -> Result<Arc<Session>, String> {
    loop {
        if let Some(started) = cell.get() {
            return started.clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn safe_name(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(name);
    (!name.is_empty() && path.components().all(|part| matches!(part, Component::Normal(_)))).then_some(path)
}

async fn add_async(cell: SessionCell, id: u64, source: Source, folder: PathBuf, peers: Vec<SocketAddr>, trackers: Vec<String>) -> Result<(), String> {
    let session = session_of(&cell).await?;
    let add = match source {
        Source::Bytes(bytes) => AddTorrent::from_bytes(bytes),
        Source::Link(link) => AddTorrent::from_url(link),
    };
    let listed = session
        .add_torrent(add, Some(AddTorrentOptions { list_only: true, initial_peers: Some(peers.clone()), ..Default::default() }))
        .await
        .map_err(|error| format!("{error:#}"))?;
    let listed = match listed {
        AddTorrentResponse::ListOnly(listed) => listed,
        AddTorrentResponse::AlreadyManaged(..) | AddTorrentResponse::Added(..) => return Err("this torrent is already in the list".into()),
    };
    let several = listed.info.iter_file_details().nth(1).is_some();
    let output = if several {
        let name = listed.info.name().map(|name| name.into_owned()).unwrap_or_default();
        folder.join(safe_name(&name).ok_or("the torrent has an unsafe folder name")?)
    } else {
        folder
    };
    let mut initial = peers;
    for peer in &listed.seen_peers {
        if !initial.contains(peer) {
            initial.push(*peer);
        }
    }
    let output = output.to_str().ok_or("the download folder name is not valid UTF-8")?.to_string();
    let response = session
        .add_torrent(
            AddTorrent::from_bytes(listed.torrent_bytes.clone()),
            Some(AddTorrentOptions {
                output_folder: Some(output),
                preferred_id: Some(id as usize),
                initial_peers: Some(initial),
                trackers: (!trackers.is_empty()).then_some(trackers),
                overwrite: true,
                ..Default::default()
            }),
        )
        .await
        .map_err(|error| format!("{error:#}"))?;
    match response {
        AddTorrentResponse::Added(..) => Ok(()),
        _ => Err("this torrent is already in the list".into()),
    }
}

fn with_session(id: u64, action: impl FnOnce(Arc<Session>, Arc<ManagedTorrent>, Arc<Notify>) -> tokio::task::JoinHandle<()>) -> Result<(), String> {
    let shared = shared();
    let engine = shared.engine.as_ref().ok_or(OFF)?;
    let Some(Ok(session)) = engine.session.get() else {
        return Err("BitTorrent is still starting".into());
    };
    let handle = session.get(TorrentIdOrHash::Id(id as usize)).ok_or("no torrent with this number")?;
    let _guard = engine.runtime.enter();
    action(session.clone(), handle, engine.refresh.clone());
    Ok(())
}

pub fn pause(id: u64) -> Result<(), String> {
    shared().keep_seeding.remove(&id);
    with_session(id, |session, handle, refresh| {
        tokio::spawn(async move {
            let _ = session.pause(&handle).await;
            refresh.notify_one();
        })
    })
}

pub fn resume(id: u64) -> Result<(), String> {
    let finished = list().iter().any(|status| status.id == id && status.state == TorrentState::Finished);
    if finished {
        shared().keep_seeding.insert(id);
    }
    with_session(id, |session, handle, refresh| {
        tokio::spawn(async move {
            if let Err(error) = session.unpause(&handle).await {
                tracing::warn!("torrent {id} did not resume: {error:#}");
            }
            refresh.notify_one();
        })
    })
}

pub fn remove(id: u64, delete_files: bool) -> Result<(), String> {
    let mut shared = shared();
    shared.keep_seeding.remove(&id);
    let was_pending = shared.pending.iter().any(|pending| pending.id == id);
    if let Some(task) = shared.tasks.remove(&id) {
        task.abort();
    }
    shared.pending.retain(|pending| pending.id != id);
    shared.statuses.retain(|status| status.id != id);
    let started = shared.engine.as_ref().and_then(|engine| match engine.session.get() {
        Some(Ok(session)) => Some((engine.runtime.handle().clone(), session.clone(), engine.refresh.clone())),
        _ => None,
    });
    drop(shared);
    wake();
    match started {
        Some((runtime, session, refresh)) => {
            let known = session.get(TorrentIdOrHash::Id(id as usize)).is_some();
            if known {
                runtime.spawn(async move {
                    if let Err(error) = session.delete(TorrentIdOrHash::Id(id as usize), delete_files).await {
                        tracing::warn!("torrent {id} was not removed: {error:#}");
                    }
                    refresh.notify_one();
                });
                Ok(())
            } else if was_pending {
                Ok(())
            } else {
                Err("no torrent with this number".into())
            }
        },
        None if was_pending => Ok(()),
        None => Err(OFF.into()),
    }
}

pub fn is_torrent_url(url: &Url) -> bool {
    match url.scheme() {
        "magnet" => url.query_pairs().any(|(key, value)| key == "xt" && value.to_ascii_lowercase().starts_with("urn:btih:")),
        "http" | "https" | "file" => url.path().to_ascii_lowercase().ends_with(".torrent"),
        _ => false,
    }
}

pub fn is_torrent_file(path: &Path) -> bool {
    if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("torrent")) {
        return true;
    }
    let mut start = [0u8; 16];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let read = file.read(&mut start).unwrap_or(0);
    let start = &start[..read];
    start.starts_with(b"d8:announce") || start.starts_with(b"d13:announce-list") || start.starts_with(b"d4:info")
}
