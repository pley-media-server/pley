//! Automatic rescans: debounced filesystem notifications plus a periodic timer
//! (for network shares where notifications are unreliable). A library whose
//! last scan failed is tried again after a growing delay
//! ([`super::scanner::ScanFailures`]).
//!
//! A notification rescans only where it changed ([`super::scope`]); the
//! periodic scan, and a burst of more changes than notifications are sure to
//! carry, rescan the whole library.
//!
//! A library is rescanned once it goes quiet, so a file still being copied
//! isn't read half-way. One that keeps changing (a long copy, a download)
//! has the titles that no longer do rescanned meanwhile
//! ([`Changes::take_settled`]), which adds and updates titles and takes
//! none away.
//!
//! What scans leave out (hidden and system folders, samples) isn't watched
//! where folders are watched one by one, and changes there count nowhere
//! ([`super::watches`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use tokio::sync::mpsc;

use super::scanner::Scanner;
use super::scope::MOST_PATHS;
use super::walk::{change_counts, is_subtitle_folder};
use super::watches::{self, Root, Watched, holders, outermost, watch_folders};
use super::{LibraryRow, get_library, list_libraries};
use crate::db::Db;
use crate::settings::SettingsStore;

const QUIET_PERIOD: Duration = Duration::from_secs(10);
/// How long changes wait for the whole library to go quiet before the
/// titles that are quiet are rescanned without the others.
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);
/// How long a watcher let go of has to give its watches back.
const LET_GO_WAIT: Duration = Duration::from_secs(5);

/// What the file system says.
#[derive(Debug)]
enum Notice {
    /// Something changed at this path.
    Changed(PathBuf),
    /// Notifications were lost (under these paths; anywhere when none).
    Missed(Vec<PathBuf>),
}

/// What changed in a library since it was last rescanned.
#[derive(Debug)]
struct Changes {
    /// When the wait began, and the last change.
    since: Instant,
    last: Instant,
    /// The paths that changed; `None`: anything may have.
    paths: Option<BTreeSet<PathBuf>>,
    /// What changed directly in the library's folders: titles' folders, and
    /// files of the library folder's own.
    entries: HashMap<PathBuf, Entry>,
}

/// An entry of a library folder, or something in it, that changed.
#[derive(Debug)]
struct Entry {
    last: Instant,
    /// Something in it changed: it is a folder.
    folder: bool,
}

impl Changes {
    fn new(at: Instant) -> Self {
        Self { since: at, last: at, paths: Some(BTreeSet::new()), entries: HashMap::new() }
    }

    /// `path`, in the library folder `root`, changed.
    fn add(&mut self, root: &Path, path: PathBuf) {
        let mut names = path.strip_prefix(root).into_iter().flat_map(Path::components);
        if let Some(name) = names.next() {
            let entry = self.entries.entry(root.join(name)).or_insert(Entry { last: self.last, folder: false });
            entry.last = self.last;
            // Subtitles beside the library folder's own files are theirs.
            let own = name.as_os_str().to_str().is_some_and(is_subtitle_folder);
            entry.folder |= names.next().is_some() && !own;
        }
        if let Some(paths) = &mut self.paths {
            paths.insert(path);
            if paths.len() > MOST_PATHS {
                self.paths = None;
            }
        }
    }

    /// What is quiet at `now` of a library whose changes have waited
    /// [`LONGEST_WAIT`], to be rescanned without the rest: titles' folders
    /// each on its own, and the files of the library folder's own (with
    /// folders moved in whole) together, as they are rescanned. Given once,
    /// unless it changes again; the rescan of the library once it is quiet
    /// looks at it with the rest.
    fn take_settled(&mut self, now: Instant) -> Vec<PathBuf> {
        if now.duration_since(self.since) < LONGEST_WAIT {
            return Vec::new();
        }
        let quiet = |entry: &Entry| now.duration_since(entry.last) >= QUIET_PERIOD;
        let own_quiet = self.entries.values().filter(|entry| !entry.folder).all(quiet);
        let settled: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|(_, entry)| quiet(entry) && (entry.folder || own_quiet))
            .map(|(path, _)| path.clone())
            .take(MOST_PATHS)
            .collect();
        // None: looked at again in a while, not at every change.
        self.since = if settled.is_empty() { self.since + QUIET_PERIOD } else { now };
        for entry in &settled {
            self.entries.remove(entry);
        }
        settled
    }
}

/// The system's notifications, for as long as it is kept.
struct Armed {
    watcher: RecommendedWatcher,
    /// Disconnected once the watcher has ended, its watches given back.
    ended: std::sync::mpsc::Receiver<()>,
}

impl Armed {
    /// Notifications sent to `tx`; folders that may be new, and need a watch
    /// of their own, to `new_folders`.
    fn new(
        roots: &[Root],
        tx: mpsc::UnboundedSender<Notice>,
        new_folders: mpsc::UnboundedSender<PathBuf>,
    ) -> notify::Result<Self> {
        let (ends, ended) = std::sync::mpsc::channel::<()>();
        let roots: BTreeSet<PathBuf> = roots.iter().map(|root| root.path.clone()).collect();
        // It runs on notify's own thread, which adds the watches: asking for
        // one here would wait for itself.
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let _ends = &ends;
            let Ok(event) = res else { return };
            if event.need_rescan() {
                let _ = tx.send(Notice::Missed(event.paths));
                // Folders made may be among what was lost.
                if watches::ONE_BY_ONE {
                    for root in &roots {
                        let _ = new_folders.send(root.clone());
                    }
                }
                return;
            }
            let new = watches::ONE_BY_ONE && may_add_folder(event.kind);
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            for path in event.paths {
                if new {
                    let _ = new_folders.send(path.clone());
                }
                let _ = tx.send(Notice::Changed(path));
            }
        })?;
        Ok(Self { watcher, ended })
    }

    /// Watches the library folders `roots`, and says why one isn't, and
    /// whether the system watches no more folders.
    fn watch(&mut self, roots: &[Root]) -> (BTreeMap<PathBuf, String>, bool) {
        let (mut problems, mut ran_out) = (BTreeMap::new(), false);
        // A folder several libraries have is watched once.
        for root in roots.iter().map(|root| &root.path).collect::<BTreeSet<_>>() {
            let watched = if watches::ONE_BY_ONE {
                self.watch_below(roots, root)
            } else {
                Watched { folders: 1, problem: self.watcher.watch(root, RecursiveMode::Recursive).err() }
            };
            ran_out |= watched.ran_out();
            if let Some(err) = watched.problem {
                problems.insert(root.clone(), problem(root, &err));
            }
        }
        (problems, ran_out)
    }

    /// Watches `folder`, and the folders in it, one by one.
    fn watch_below(&mut self, roots: &[Root], folder: &Path) -> Watched {
        watch_folders(roots, folder, |folder| self.watcher.watch(folder, RecursiveMode::NonRecursive))
    }

    /// Lets go of the watches, and waits until they are given back.
    fn end(self) {
        drop(self.watcher);
        let _ = self.ended.recv_timeout(LET_GO_WAIT);
    }
}

/// Whether what an event of this kind names may be a folder that wasn't
/// there before. That a folder was moved in isn't told from a file.
fn may_add_folder(kind: EventKind) -> bool {
    matches!(kind, EventKind::Create(CreateKind::Folder) | EventKind::Modify(ModifyKind::Name(RenameMode::To)))
}

/// Why the library folder `root` isn't watched, or not all of it.
fn problem(root: &Path, err: &notify::Error) -> String {
    format!("{}: {err}", root.display())
}

pub struct LibraryWatcher {
    db: Db,
    scanner: Arc<Scanner>,
    settings: Arc<SettingsStore>,
    armed: Mutex<Option<Armed>>,
    roots: Mutex<Arc<[Root]>>,
    /// Why folders aren't watched, though they should be, by library folder
    /// (by no path: all of them). Written with `armed` held.
    problems: Mutex<BTreeMap<PathBuf, String>>,
    /// One [`Self::reload`] at a time: the last one has the libraries as
    /// they are.
    reloading: tokio::sync::Mutex<()>,
    tx: mpsc::UnboundedSender<Notice>,
    new_folders: mpsc::UnboundedSender<PathBuf>,
}

impl LibraryWatcher {
    pub fn new(db: Db, scanner: Arc<Scanner>, settings: Arc<SettingsStore>) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (new_folders, added) = mpsc::unbounded_channel();
        let watcher = Arc::new(Self {
            db,
            scanner,
            settings,
            armed: Mutex::new(None),
            roots: Mutex::new(Arc::new([])),
            problems: Mutex::default(),
            reloading: tokio::sync::Mutex::default(),
            tx,
            new_folders,
        });
        tokio::spawn(watcher.clone().debounce(rx));
        tokio::spawn(watcher.clone().periodic());
        if watches::ONE_BY_ONE {
            tokio::spawn(watcher.clone().follow(added));
        }
        watcher
    }

    /// Why library folders aren't watched, though they should be: one for
    /// each folder, or one for them all.
    pub fn problems(&self) -> Vec<String> {
        self.problems.lock().values().cloned().collect()
    }

    /// Re-read the library list and (re)arm filesystem watches.
    pub async fn reload(self: &Arc<Self>) {
        // A task of its own, which goes on when the request that asked for
        // it is dropped.
        let watcher = self.clone();
        let reload = tokio::spawn(async move {
            let _turn = watcher.reloading.lock().await;
            let libraries = match list_libraries(&watcher.db).await {
                Ok(libs) => libs,
                Err(err) => {
                    tracing::warn!("cannot load libraries for watching: {err}");
                    return;
                }
            };
            let roots = libraries.iter().flat_map(|library| {
                let (id, kind) = (library.id, library.kind());
                library.paths().into_iter().map(move |path| Root { path, library: id, kind })
            });
            *watcher.roots.lock() = roots.collect();
            let arming = watcher.clone();
            if let Err(err) = tokio::task::spawn_blocking(move || arming.arm()).await {
                tracing::warn!("watching library folders failed: {err}");
            }
        });
        let _ = reload.await;
    }

    /// Watches the library folders as they now are, in place of those watched
    /// before. Folders made meanwhile wait for it ([`Self::follow`]).
    fn arm(&self) {
        let roots = self.roots.lock().clone();
        let mut armed = self.armed.lock();
        // notify's watcher on Windows wakes ten times a second for as long
        // as it lives: none without folders to watch.
        if !self.settings.get().watch_libraries || roots.is_empty() {
            *armed = None;
            self.problems.lock().clear();
            return;
        }
        let mut new = match Armed::new(&roots, self.tx.clone(), self.new_folders.clone()) {
            Ok(new) => new,
            Err(err) => {
                tracing::warn!("file watching unavailable: {err}");
                *self.problems.lock() = BTreeMap::from([(PathBuf::new(), err.to_string())]);
                return;
            }
        };
        let (mut problems, ran_out) = new.watch(&roots);
        // The watches before these count too for as long as they are held,
        // which is until now so that no change goes unnoticed: without them
        // there may be enough.
        if ran_out && let Some(old) = armed.take() {
            old.end();
            (problems, _) = new.watch(&roots);
            let _ = self.tx.send(Notice::Missed(roots.iter().map(|root| root.path.clone()).collect()));
        }
        for problem in problems.values() {
            tracing::warn!("cannot watch {problem}");
        }
        *self.problems.lock() = problems;
        *armed = Some(new);
    }

    /// Watches the folders made in, or moved into, those watched one by one.
    async fn follow(self: Arc<Self>, mut added: mpsc::UnboundedReceiver<PathBuf>) {
        let mut paths = Vec::new();
        while added.recv_many(&mut paths, 4096).await > 0 {
            let (watcher, paths) = (self.clone(), std::mem::take(&mut paths));
            if let Err(err) = tokio::task::spawn_blocking(move || watcher.watch_added(paths)).await {
                tracing::warn!("watching new folders failed: {err}");
            }
        }
    }

    fn watch_added(&self, paths: Vec<PathBuf>) {
        let mut armed = self.armed.lock();
        let Some(armed) = armed.as_mut() else { return };
        let roots = self.roots.lock().clone();
        for folder in outermost(&roots, paths) {
            let watched = armed.watch_below(&roots, &folder);
            if watched.ran_out()
                && let Some(err) = &watched.problem
            {
                let mut problems = self.problems.lock();
                for root in holders(&roots, &folder).into_values() {
                    problems.entry(root.path.clone()).or_insert_with(|| {
                        let problem = problem(&root.path, err);
                        tracing::warn!("cannot watch {problem}");
                        problem
                    });
                }
            } else if let Some(err) = &watched.problem {
                // One folder, which may be opened up or deleted later.
                tracing::warn!("cannot watch {}", problem(&folder, err));
            }
            // What was put in it before it was watched went unnoticed, in
            // the library folders in it too.
            if watched.folders > 0 {
                for root in roots.iter().filter(|root| root.path.starts_with(&folder)) {
                    let _ = self.tx.send(Notice::Changed(root.path.clone()));
                }
                let _ = self.tx.send(Notice::Changed(folder));
            }
        }
    }

    async fn debounce(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<Notice>) {
        let mut pending: HashMap<i64, Changes> = HashMap::new();
        loop {
            tokio::select! {
                notice = rx.recv() => {
                    let Some(notice) = notice else { break };
                    note(&mut pending, &self.roots.lock(), notice, Instant::now());
                }
                // A look every second while a library waits for its quiet
                // period; with none waiting, nothing to look at until a
                // change comes.
                _ = tokio::time::sleep(Duration::from_secs(1)), if !pending.is_empty() => {}
            }
            let now = Instant::now();
            let due: Vec<i64> = pending
                .iter()
                .filter(|(_, changes)| {
                    now.duration_since(changes.last) >= QUIET_PERIOD
                        || now.duration_since(changes.since) >= LONGEST_WAIT
                })
                .map(|(id, _)| *id)
                .collect();
            let interval = self.settings.get().scan_interval_minutes as i64 * 60;
            for id in due {
                let Some(changes) = pending.get_mut(&id) else { continue };
                let quiet = now.duration_since(changes.last) >= QUIET_PERIOD;
                // Try again once the running scan finished, or once a library
                // whose last scan failed has waited.
                if self.scanner.is_scanning(id) || self.scanner.backing_off(id, interval) {
                    if quiet {
                        (changes.since, changes.last) = (now, now);
                    }
                    continue;
                }
                if !quiet {
                    let settled = changes.take_settled(now);
                    if !settled.is_empty() {
                        tracing::info!(
                            "library {id} keeps changing: rescanning the {} places in it that don't",
                            settled.len()
                        );
                        self.scanner.enqueue_settled(id, settled);
                    }
                    continue;
                }
                let Some(changes) = pending.remove(&id) else { continue };
                match changes.paths {
                    Some(paths) => {
                        tracing::info!("changes detected in library {id} at {} paths, rescanning there", paths.len());
                        self.scanner.enqueue_changes(id, paths.into_iter().collect());
                    }
                    None => {
                        tracing::info!("changes detected in library {id}, rescanning");
                        self.scanner.enqueue(id, false);
                    }
                }
            }
        }
    }

    async fn periodic(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let interval = self.settings.get().scan_interval_minutes as i64 * 60;
            if interval == 0 {
                continue;
            }
            let Ok(libraries) = list_libraries(&self.db).await else { continue };
            self.scan_due(libraries, interval).await;
        }
    }

    /// Queues the periodic scans that are due of `libraries`, as they were
    /// when listed.
    pub(crate) async fn scan_due(&self, libraries: Vec<LibraryRow>, interval: i64) {
        for lib in libraries {
            // A failed scan leaves `walked_at` as it was: the scanner
            // spaces out the next tries.
            if !self.scanner.due(&lib, interval) || self.scanner.is_scanning(lib.id) {
                continue;
            }
            // Its scan may have ended since it was listed: with none under
            // way, the library as it is now says when the last one was.
            if let Ok(Some(lib)) = get_library(&self.db, lib.id).await
                && self.scanner.due(&lib, interval)
            {
                self.scanner.enqueue(lib.id, false);
            }
        }
    }
}

/// Notes `notice`, come `at`, in the changes `pending` for the libraries of
/// `roots`: a change waits for its library to go quiet again.
fn note(pending: &mut HashMap<i64, Changes>, roots: &[Root], notice: Notice, at: Instant) {
    fn changes(pending: &mut HashMap<i64, Changes>, id: i64, at: Instant) -> &mut Changes {
        let changes = pending.entry(id).or_insert_with(|| Changes::new(at));
        changes.last = at;
        changes
    }
    match notice {
        // What scans leave out doesn't count: a recording being written
        // (`.pley-recordings`) or a NAS making thumbnails (`@eaDir`) changes
        // every moment for hours, and its library would never go quiet.
        Notice::Changed(path) => {
            for (id, root) in holders(roots, &path) {
                if path.strip_prefix(&root.path).is_ok_and(|rel| change_counts(rel, root.kind)) {
                    changes(pending, id, at).add(&root.path, path.clone());
                }
            }
        }
        Notice::Missed(paths) if paths.is_empty() => {
            let mut ids: Vec<i64> = roots.iter().map(|root| root.library).collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                changes(pending, id, at).paths = None;
            }
        }
        Notice::Missed(paths) => {
            for path in paths {
                for id in holders(roots, &path).into_keys() {
                    changes(pending, id, at).paths = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::LibraryKind;

    fn root(path: &str, library: i64, kind: LibraryKind) -> Root {
        Root { path: PathBuf::from(path), library, kind }
    }

    #[test]
    fn a_change_waits_in_each_library_that_shares_the_folder() {
        let roots = [root("/media/movies", 1, LibraryKind::Movies), root("/media/movies/kids", 2, LibraryKind::Movies)];
        let at = Instant::now();
        let mut pending = HashMap::new();
        let film = PathBuf::from("/media/movies/kids/Up (2009)/Up.mkv");
        note(&mut pending, &roots, Notice::Changed(film.clone()), at);
        for (id, entry) in [(1, "/media/movies/kids"), (2, "/media/movies/kids/Up (2009)")] {
            let changes = &pending[&id];
            assert_eq!(changes.paths, Some(BTreeSet::from([film.clone()])), "library {id}");
            assert!(changes.entries[Path::new(entry)].folder, "library {id}: {:?}", changes.entries);
        }
        note(&mut pending, &roots, Notice::Missed(vec![PathBuf::from("/media/movies/kids")]), at);
        assert!(pending[&1].paths.is_none() && pending[&2].paths.is_none());
    }

    #[tokio::test]
    async fn a_library_whose_first_scan_a_restart_cut_short_is_scanned_as_the_server_starts() {
        let dir = crate::testing::tempdir();
        let mut config = crate::config::Config::for_data_dir(dir.path());
        config.transcoder_path = Some(dir.path().join("no-transcoder-in-tests"));
        let db = Db::open(&config.db_path()).await.unwrap();
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Movies', 'movies', '[]', 0)",
        )
        .execute(&db.write)
        .await
        .unwrap();
        db.close().await;

        let state = crate::state::AppState::init(config).await.unwrap();
        for _ in 0..400 {
            if get_library(&state.db, 1).await.unwrap().unwrap().walked_at.is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it wasn't scanned");
    }

    #[test]
    fn what_scans_leave_out_is_no_change() {
        let roots = [
            root("/media/shared", 1, LibraryKind::Movies),
            root("/media/shared", 2, LibraryKind::Music),
            root("/media/shared/.own", 3, LibraryKind::Movies),
        ];
        let changed = |rel: &str| {
            let mut pending = HashMap::new();
            let path = Path::new("/media/shared").join(rel);
            note(&mut pending, &roots, Notice::Changed(path), Instant::now());
            let mut libraries: Vec<i64> = pending.into_keys().collect();
            libraries.sort_unstable();
            libraries
        };
        for left_out in
            ["@eaDir/a.jpg", "A/@eaDir/a.flac/SYNOINDEX", "#recycle/Old.mkv", "A/.b.mkv.part", ".c", ".plexmatch"]
        {
            assert!(changed(left_out).is_empty(), "{left_out}");
        }
        assert_eq!(changed("A/a.flac"), [1, 2]);
        assert_eq!(changed(""), [1, 2], "the library folder itself");
        assert_eq!(changed("A/Sample/a.flac"), [2], "music has no samples");
        assert_eq!(changed("A/.plexmatch"), [1], "a hint for the movies and shows of a folder");
        assert_eq!(changed(".own/A/a.mkv"), [3]);
    }

    /// What the system watches, by the inode of each folder, as it says
    /// itself. Other tests' watches are among them.
    #[cfg(target_os = "linux")]
    fn watched_inodes() -> std::collections::HashSet<u64> {
        let fds = std::fs::read_dir("/proc/self/fdinfo").unwrap().flatten();
        let infos = fds.filter_map(|fd| std::fs::read_to_string(fd.path()).ok()).collect::<String>();
        let watches = infos.lines().filter(|line| line.starts_with("inotify "));
        let inodes = watches.filter_map(|line| line.split(' ').find_map(|field| field.strip_prefix("ino:")));
        inodes.map(|inode| u64::from_str_radix(inode, 16).unwrap()).collect()
    }

    /// Folders are watched as they come, whichever way, and those that
    /// scans leave out never are.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn folders_are_watched_as_they_come_and_what_scans_leave_out_never_is() {
        use std::os::unix::fs::MetadataExt;

        let dir = crate::testing::tempdir();
        let media = dir.path().join("media");
        let folder = |rel: &str| std::fs::create_dir_all(media.join(rel)).unwrap();
        folder("Band/Album/@eaDir/01 - Song.flac");
        folder(".kids/music/Band");
        let mut config = crate::config::Config::for_data_dir(&dir.path().join("data"));
        config.transcoder_path = Some(dir.path().join("no-transcoder-in-tests"));
        let state = crate::state::AppState::init(config).await.unwrap();
        sqlx::query("INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Music', 'music', ?, 0)")
            .bind(serde_json::json!([media]).to_string())
            .execute(&state.db.write)
            .await
            .unwrap();
        sqlx::query("INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (2, 'Kids', 'music', ?, 0)")
            .bind(serde_json::json!([media.join(".kids/music")]).to_string())
            .execute(&state.db.write)
            .await
            .unwrap();
        let settings = serde_json::from_value(serde_json::json!({ "watch_libraries": true })).unwrap();
        state.settings.update(&state.db, settings).await.unwrap();
        state.watcher.reload().await;
        assert_eq!(state.watcher.problems(), [""; 0]);

        let is_watched = |rel: &str| watched_inodes().contains(&std::fs::metadata(media.join(rel)).unwrap().ino());
        for rel in ["", "Band", "Band/Album", ".kids/music/Band"] {
            assert!(is_watched(rel), "{rel}");
        }
        // Made one in the other, moved in whole, renamed, made again, and
        // renamed from what scans leave out.
        folder("New/Deep/Deeper/Deepest/@eaDir");
        std::fs::create_dir_all(dir.path().join("outside/CD 1/@eaDir")).unwrap();
        std::fs::rename(dir.path().join("outside"), media.join("Moved in")).unwrap();
        std::fs::rename(media.join("Band"), media.join("Renamed")).unwrap();
        folder("Again/One");
        std::fs::remove_dir_all(media.join("Again")).unwrap();
        folder("Again/Two");
        folder(".unpacking/CD 1");
        std::fs::rename(media.join(".unpacking"), media.join("Unpacked")).unwrap();
        std::fs::remove_dir_all(media.join(".kids")).unwrap();
        folder(".kids/music/New band");
        // One that can't be read, moved in before those looked for below.
        let closed = dir.path().join("Closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o300)).unwrap();
        std::fs::rename(&closed, media.join("Closed")).unwrap();
        folder("Last");
        for rel in [
            "New/Deep/Deeper/Deepest",
            "Moved in/CD 1",
            "Renamed/Album",
            "Again/Two",
            "Unpacked/CD 1",
            ".kids/music/New band",
            "Last",
        ] {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !is_watched(rel) {
                assert!(Instant::now() < deadline, "{rel} isn't watched");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        assert_eq!(state.watcher.problems(), [""; 0], "one folder that can't be read is none");
        std::fs::set_permissions(media.join("Closed"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        for rel in ["Renamed/Album/@eaDir", "New/Deep/Deeper/Deepest/@eaDir", "Moved in/CD 1/@eaDir"] {
            assert!(!is_watched(rel), "{rel} is watched");
        }
    }

    #[test]
    fn changes_are_kept_by_library_until_there_are_too_many_to_trust() {
        let roots = [root("/media/movies", 1, LibraryKind::Movies), root("/media/tv", 2, LibraryKind::Shows)];
        let start = Instant::now();
        let mut pending = HashMap::new();
        let changed = |path: &str| Notice::Changed(PathBuf::from(path));
        note(&mut pending, &roots, changed("/media/movies/Film (2001)/Film (2001).mkv"), start);
        note(&mut pending, &roots, changed("/media/movies/Film (2001)/Film (2001).en.srt"), start);
        note(&mut pending, &roots, changed("/media/elsewhere/x.mkv"), start);
        note(&mut pending, &roots, changed("/media/tv/.pley-recordings/7.ts"), start);
        assert!(!pending.contains_key(&2), "a recording being written isn't a change");
        let later = start + Duration::from_secs(3);
        note(&mut pending, &roots, changed("/media/tv/Show/Season 1/Show - S01E01.mkv"), later);
        let paths = |id: i64, pending: &HashMap<i64, Changes>| {
            pending[&id]
                .paths
                .as_ref()
                .map(|paths| paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>())
        };
        assert_eq!(pending.len(), 2);
        assert_eq!(
            paths(1, &pending),
            Some(vec![
                "/media/movies/Film (2001)/Film (2001).en.srt".into(),
                "/media/movies/Film (2001)/Film (2001).mkv".into()
            ])
        );
        assert_eq!((pending[&1].last, pending[&2].last), (start, later), "each library goes quiet on its own");

        // A folder of titles at once: the whole library.
        for n in 0..=MOST_PATHS {
            note(&mut pending, &roots, changed(&format!("/media/tv/Show {n}/Show {n} - S01E01.mkv")), later);
        }
        assert_eq!(paths(2, &pending), None);
        assert!(paths(1, &pending).is_some());
        // Notifications lost somewhere: every library.
        note(&mut pending, &roots, Notice::Missed(Vec::new()), later);
        assert_eq!((paths(1, &pending), paths(2, &pending)), (None, None));
        let mut pending = HashMap::new();
        note(&mut pending, &roots, Notice::Missed(vec![PathBuf::from("/media/tv/Show")]), later);
        assert_eq!(pending.len(), 1);
        assert_eq!(paths(2, &pending), None);
    }

    #[test]
    fn what_is_quiet_is_rescanned_without_a_long_copy_beside_it() {
        let roots = [root("/media/movies", 1, LibraryKind::Movies)];
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut pending = HashMap::new();
        let change = |pending: &mut HashMap<i64, Changes>, path: &str, secs| {
            note(pending, &roots, Notice::Changed(roots[0].path.join(path)), at(secs))
        };
        let settled = |pending: &mut HashMap<i64, Changes>, secs| {
            let mut settled = pending.get_mut(&1).unwrap().take_settled(at(secs));
            settled.sort();
            settled
                .iter()
                .map(|p| p.strip_prefix("/media/movies").unwrap().to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        // Films copied one after another, one moved in whole, and a last one
        // that takes a while.
        change(&mut pending, "One (2001)", 0);
        change(&mut pending, "One (2001)/One (2001).mkv", 60);
        change(&mut pending, "Two (2002)/Two (2002).mkv", 120);
        change(&mut pending, "Moved (2003)", 130);
        for secs in 130..=600 {
            change(&mut pending, "Long (2004)/Long (2004).mkv", secs);
        }
        assert!(settled(&mut pending, 299).is_empty(), "the library may still go quiet");
        assert_eq!(settled(&mut pending, 600), ["Moved (2003)", "One (2001)", "Two (2002)"]);
        // All of it is looked at again once the long one is done.
        assert_eq!(pending[&1].paths.as_ref().map(BTreeSet::len), Some(5));

        // A film in the library folder itself is read with the others there:
        // none is while one is being copied.
        change(&mut pending, "Loose (2005).mkv", 610);
        change(&mut pending, "Subs/Loose (2005).srt", 610);
        change(&mut pending, "Three (2006)/Three (2006).mkv", 610);
        change(&mut pending, "Loose too (2007).mkv", 899);
        change(&mut pending, "Long (2004)/Long (2004).mkv", 900);
        assert!(settled(&mut pending, 899).is_empty(), "it waits as long again");
        assert_eq!(settled(&mut pending, 900), ["Three (2006)"]);
        change(&mut pending, "Long (2004)/Long (2004).mkv", 1200);
        assert_eq!(settled(&mut pending, 1200), ["Loose (2005).mkv", "Loose too (2007).mkv", "Subs"]);

        // More folders than notifications are sure to carry: the finished
        // ones a part at a time, and the whole library once it is quiet.
        for n in 0..=MOST_PATHS {
            change(&mut pending, &format!("Film {n}/Film {n}.mkv"), 1210);
        }
        change(&mut pending, "Long (2004)/Long (2004).mkv", 1500);
        assert_eq!(settled(&mut pending, 1500).len(), MOST_PATHS);
        assert_eq!(pending[&1].paths, None);
        change(&mut pending, "Long (2004)/Long (2004).mkv", 1800);
        assert_eq!(settled(&mut pending, 1800).len(), 1);
    }
}
