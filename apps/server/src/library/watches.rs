//! Which folders the library watcher watches: those a scan walks, and no
//! others ([`super::walk::goes_into`]).
//!
//! Linux watches folders one by one, and a user may watch only so many
//! (`fs.inotify.max_user_watches`, often 8192 on a NAS). Synology keeps an
//! `@eaDir` in each folder, with a folder in it for each file: watched, they
//! take more of them than the library does. So Pley picks the folders
//! itself there, where notify can only watch all that is in a folder. macOS
//! and Windows watch a whole library folder at once, at no cost for what is
//! in it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::FileType;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notify::{Error, ErrorKind};

use super::LibraryKind;
use super::walk::{Trail, goes_into};

/// Whether folders are watched one by one.
pub const ONE_BY_ONE: bool = cfg!(target_os = "linux");

/// A folder of a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub library: i64,
    pub kind: LibraryKind,
}

/// The libraries a path is in, each with its folder that holds the path: the
/// deepest, as a library's folders can be nested. Libraries can share a
/// folder, or have one inside another's.
pub fn holders<'a>(roots: &'a [Root], path: &Path) -> BTreeMap<i64, &'a Root> {
    let mut holders: BTreeMap<i64, &Root> = BTreeMap::new();
    for root in roots.iter().filter(|root| path.starts_with(&root.path)) {
        let deepest = holders.entry(root.library).or_insert(root);
        // Both hold the path: one is inside the other.
        if root.path.starts_with(&deepest.path) {
            *deepest = root;
        }
    }
    holders
}

/// The library folder whose walk leads to watching `folder`, if one does: a
/// scan goes into it (libraries that share a folder don't all leave out the
/// same), or a library folder is in it, which comes and goes with it even
/// where the library around it leaves it out.
fn watched_from<'a>(roots: &'a [Root], folder: &Path) -> Option<&'a Root> {
    let holders = holders(roots, folder);
    let mut walks = holders.values().filter(|root| {
        let rel = folder.strip_prefix(&root.path);
        rel.is_ok_and(|rel| goes_into(rel, root.kind))
    });
    let leads_on = || roots.iter().any(|root| root.path.starts_with(folder));
    walks.next().or_else(|| holders.values().next().filter(|_| leads_on())).copied()
}

/// The folders among `paths` to watch with all that is in them: not one
/// that is in another, nor what isn't watched.
pub fn outermost(roots: &[Root], paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let watched: BTreeSet<PathBuf> = paths.into_iter().filter(|path| watched_from(roots, path).is_some()).collect();
    let mut outermost: Vec<PathBuf> = Vec::new();
    // In order, a folder comes right before all that is in it.
    for path in watched {
        if outermost.last().is_none_or(|folder| !path.starts_with(folder)) {
            outermost.push(path);
        }
    }
    outermost
}

/// What came of watching a folder and those in it.
#[derive(Debug, Default)]
pub struct Watched {
    pub folders: usize,
    /// Why one of them isn't watched: the first.
    pub problem: Option<Error>,
}

impl Watched {
    /// Whether the system watches no more folders.
    pub fn ran_out(&self) -> bool {
        self.problem.as_ref().is_some_and(|err| matches!(err.kind, ErrorKind::MaxFilesWatch))
    }
}

/// Has `watch` watch `top`, a library folder or one in it, and the folders
/// in it that scans walk, links to folders followed as they do. Nothing when
/// `top` isn't a folder to watch, or is gone.
///
/// Each folder is watched before it is listed: one made in it meanwhile is
/// then in the listing, or noticed, or both. Listed first, it could be in
/// neither, and never be watched.
pub fn watch_folders(roots: &[Root], top: &Path, mut watch: impl FnMut(&Path) -> notify::Result<()>) -> Watched {
    let mut watched = Watched::default();
    let Some(root) = watched_from(roots, top) else { return watched };
    let mut folders = Vec::from_iter(trail_to(&root.path, top));
    while let Some(folder) = folders.pop() {
        match watch(&folder.path) {
            Ok(()) => watched.folders += 1,
            // Deleted or moved away since it was listed.
            Err(err) if is_gone(&err) && folder.path != root.path => continue,
            Err(err) => {
                let ran_out = matches!(err.kind, ErrorKind::MaxFilesWatch);
                // That the limit was reached says more than any other.
                if ran_out || watched.problem.is_none() {
                    watched.problem = Some(err);
                }
                if ran_out {
                    return watched;
                }
                continue;
            }
        }
        let Ok(entries) = std::fs::read_dir(&folder.path) else { continue };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else { continue };
            if !file_type.is_dir() && !file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if watched_from(roots, &path).is_some() && is_followed(&folder, &path, file_type) {
                folders.push(Trail::new(path, Some(folder.clone())));
            }
        }
    }
    watched
}

/// The way from the library folder `root` to the folder `top` in it; `None`
/// when a walk doesn't get there.
fn trail_to(root: &Path, top: &Path) -> Option<Arc<Trail>> {
    let mut trail = Trail::new(root.to_owned(), None);
    for name in top.strip_prefix(root).ok()?.components() {
        let path = trail.path.join(name);
        let file_type = std::fs::symlink_metadata(&path).ok()?.file_type();
        if !is_followed(&trail, &path, file_type) {
            return None;
        }
        trail = Trail::new(path, Some(trail));
    }
    Some(trail)
}

/// Whether `path`, in the last folder of `trail`, is a folder, or a link to
/// one that isn't on the way there.
fn is_followed(trail: &Trail, path: &Path, file_type: FileType) -> bool {
    file_type.is_dir() || (file_type.is_symlink() && path.is_dir() && matches!(trail.leads_back(path), Ok(None)))
}

fn is_gone(err: &Error) -> bool {
    match &err.kind {
        ErrorKind::PathNotFound => true,
        ErrorKind::Io(err) => err.kind() == std::io::ErrorKind::NotFound,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::library::walk::walk;
    use crate::testing::tempdir;

    fn root(path: impl Into<PathBuf>, library: i64, kind: LibraryKind) -> Root {
        Root { path: path.into(), library, kind }
    }

    fn folder(root: &Path, rel: &str) -> PathBuf {
        let path = root.join(rel);
        std::fs::create_dir_all(&path).unwrap();
        // A scan keeps the folders it finds a picture in: one in each.
        for folder in path.ancestors().take_while(|folder| folder.starts_with(root)) {
            std::fs::write(folder.join("poster.jpg"), b"x").unwrap();
        }
        path
    }

    /// The folders watched from `top` down.
    fn watched(roots: &[Root], top: &Path) -> BTreeSet<PathBuf> {
        let mut folders = BTreeSet::new();
        let done = watch_folders(roots, top, |folder| {
            assert!(folders.insert(folder.to_owned()), "{} is watched twice", folder.display());
            Ok(())
        });
        assert!(done.problem.is_none(), "{done:?}");
        assert_eq!(done.folders, folders.len());
        folders
    }

    #[test]
    fn changes_go_to_every_library_that_holds_them_whatever_the_order() {
        let movies = root("/media/movies", 1, LibraryKind::Movies);
        let kids = root("/media/movies/kids", 2, LibraryKind::Movies);
        let also_kids = root("/media/movies/kids", 3, LibraryKind::Movies);
        // The third has the folder around it too: the deepest is the one.
        let all = root("/media/movies", 3, LibraryKind::Movies);
        let mut roots = [movies, kids, also_kids, all];
        for _ in 0..2 {
            let held = |path: &str| {
                let held = holders(&roots, Path::new(path)).into_iter();
                held.map(|(id, root)| (id, root.path.to_str().unwrap().to_owned())).collect::<Vec<_>>()
            };
            let own = |id: i64, root: &str| (id, root.to_owned());
            assert_eq!(
                held("/media/movies/kids/Up (2009)/Up.mkv"),
                [own(1, "/media/movies"), own(2, "/media/movies/kids"), own(3, "/media/movies/kids")]
            );
            assert_eq!(held("/media/movies/Heat (1995).mkv"), [own(1, "/media/movies"), own(3, "/media/movies")]);
            assert_eq!(held("/media/movies-4k/Heat (1995).mkv"), []);
            assert_eq!(held("/media/music/Song.mp3"), []);
            roots.reverse();
        }
    }

    #[test]
    fn the_folders_watched_are_those_a_scan_walks() {
        let dir = tempdir();
        // In a hidden folder: a library folder is walked wherever it is.
        let top = folder(dir.path(), ".media/library");
        for rel in [
            "Film (2001)/@eaDir/Film (2001).mkv",
            "Film (2001)/Sample",
            "Film (2001)/Subs",
            "Show/Season 1/@eaDir/Show - S01E01.mkv",
            "Show/.plexmatch",
            "Show/.hidden/Season 2",
            "@eaDir/Film (2001)",
            "#recycle/Old (1999)",
            "#snapshot/Film (2001)",
            "$RECYCLE.BIN/1",
            "System Volume Information/1",
            ".pley-recordings/1",
            "samples/1",
        ] {
            folder(&top, rel);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let elsewhere = folder(dir.path(), ".elsewhere");
            folder(&elsewhere, "Inside/@eaDir");
            symlink(&elsewhere, top.join("Linked")).unwrap();
            symlink(&elsewhere, top.join("@eaDir/Linked")).unwrap();
            symlink(&elsewhere, top.join("Show/@EADIR")).unwrap();
            symlink(&top, top.join("Show/Back")).unwrap();
            symlink(dir.path().join("nowhere"), top.join("Broken")).unwrap();
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            std::fs::create_dir(top.join(std::ffi::OsStr::from_bytes(b"Caf\xe9"))).unwrap();
        }
        for kind in [LibraryKind::Movies, LibraryKind::Shows, LibraryKind::Music, LibraryKind::Audiobooks] {
            let scanned: BTreeSet<PathBuf> = walk(std::slice::from_ref(&top), kind).sidecars.into_keys().collect();
            assert!(scanned.contains(&top.join("Show/Season 1")), "{scanned:?}");
            assert_eq!(scanned.contains(&top.join("Film (2001)/Sample")), kind.is_audio());
            assert_eq!(watched(&[root(&top, 1, kind)], &top), scanned, "{kind:?}");
        }
    }

    #[test]
    fn libraries_that_share_a_folder_watch_what_one_of_them_scans() {
        let dir = tempdir();
        let sample = folder(dir.path(), "Sample");
        folder(dir.path(), "@eaDir");
        let movies = root(dir.path(), 1, LibraryKind::Movies);
        let music = root(dir.path(), 2, LibraryKind::Music);
        let only = BTreeSet::from([dir.path().to_owned()]);
        assert_eq!(watched(std::slice::from_ref(&movies), dir.path()), only);
        assert_eq!(watched(&[movies, music], dir.path()), BTreeSet::from([dir.path().to_owned(), sample]));
    }

    #[test]
    fn what_leads_to_a_library_folder_is_watched_though_others_leave_it_out() {
        let dir = tempdir();
        let show = folder(dir.path(), ".kids/tv/Show");
        folder(dir.path(), ".kids/other");
        let (kids, tv) = (dir.path().join(".kids"), dir.path().join(".kids/tv"));
        let all = root(dir.path(), 1, LibraryKind::Movies);
        let roots = [all.clone(), root(&tv, 2, LibraryKind::Shows)];
        let in_kids = BTreeSet::from([kids.clone(), tv, show]);
        assert_eq!(watched(&roots, &kids), in_kids);
        assert_eq!(watched(&roots, dir.path()), &in_kids | &BTreeSet::from([dir.path().to_owned()]));
        assert!(watched(&[all], &kids).is_empty());
        assert!(watched(&roots[1..], &kids).is_empty(), "no library has the folder around it");
    }

    #[test]
    fn a_new_folder_is_watched_unless_scans_leave_out_it_or_one_it_is_in() {
        let dir = tempdir();
        let season = folder(dir.path(), "Show/Season 1");
        folder(&season, "@eaDir/Show - S01E01.mkv");
        let roots = [root(dir.path(), 1, LibraryKind::Shows)];
        let show = dir.path().join("Show");
        assert_eq!(watched(&roots, &show), BTreeSet::from([show.clone(), season.clone()]));
        for left_out in ["Show/Season 1/@eaDir", "Show/Season 1/@eaDir/Show - S01E01.mkv", "Show/poster.jpg", "Gone"] {
            assert!(watched(&roots, &dir.path().join(left_out)).is_empty(), "{left_out}");
        }
        assert!(watched(&roots, Path::new("/elsewhere")).is_empty());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), season.join("Back")).unwrap();
            assert!(watched(&roots, &season.join("Back")).is_empty(), "it leads back to the library folder");
        }

        let paths = ["Show/Season 1", "Show", "@eaDir", "Show 2", "Show/Season 1/@eaDir", "Show/Season 1/Extras"];
        let paths = paths.iter().map(|rel| dir.path().join(rel)).collect();
        assert_eq!(outermost(&roots, paths), [show, dir.path().join("Show 2")]);
    }

    /// btrfs leaves out of a listing what was made since it was begun.
    #[test]
    fn a_folder_is_watched_before_it_is_listed() {
        let dir = tempdir();
        let roots = [root(dir.path(), 1, LibraryKind::Movies)];
        let mut folders = Vec::new();
        watch_folders(&roots, dir.path(), |folder| {
            if folders.len() < 5 {
                std::fs::create_dir(folder.join("Made meanwhile")).unwrap();
            }
            folders.push(folder.to_owned());
            Ok(())
        });
        assert_eq!(folders.len(), 6, "{folders:?}");
    }

    #[test]
    fn one_folder_that_cant_be_watched_leaves_the_others_watched_until_there_are_too_many() {
        let dir = tempdir();
        for name in ["A", "B", "C", "D"] {
            folder(dir.path(), name);
        }
        let roots = [root(dir.path(), 1, LibraryKind::Movies)];
        let failing = |error: fn() -> Error| {
            let mut asked = 0;
            let watched = watch_folders(&roots, dir.path(), |_| {
                asked += 1;
                if asked == 3 { Err(error()) } else { Ok(()) }
            });
            (asked, watched.folders, watched.ran_out(), watched.problem.is_some())
        };
        assert_eq!(failing(Error::path_not_found), (5, 4, false, false), "gone meanwhile");
        assert_eq!(failing(|| Error::io(io::ErrorKind::NotFound.into())), (5, 4, false, false), "gone meanwhile");
        assert_eq!(failing(|| Error::io(io::ErrorKind::PermissionDenied.into())), (5, 4, false, true));
        assert_eq!(failing(|| Error::new(ErrorKind::MaxFilesWatch)), (3, 2, true, true));

        let gone = watch_folders(&roots, dir.path(), |_| Err(Error::path_not_found()));
        assert!(gone.problem.is_some(), "a library folder that is gone is a problem");
    }
}
