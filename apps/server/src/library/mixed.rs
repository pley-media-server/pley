//! Mixed video folders. Classify from the walk alone, before comparing
//! with previous scans. An unchanged video can gain or lose a tvshow.nfo.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::parse::{episode_prefix, season_from_dir, show_dir, title_and_year};
use super::walk::{Walked, is_strm};
use super::{FolderKind, LibraryKind};
use crate::util::normalize_key;

/// The root to give the episode parser, or None for a movie. A show
/// under a grouping folder is named after the show, not the group.
pub(super) fn episode_root<'a>(path: &'a Path, root: &'a Path, shows: &HashSet<&Path>) -> Option<&'a Path> {
    let parent = path.parent()?;
    for dir in parent.ancestors().take_while(|dir| *dir != root) {
        if shows.contains(dir) {
            return dir.parent();
        }
        if season_from_dir(dir.file_name()?.to_str()?).is_some() {
            let show = dir.parent()?;
            return if show == root { Some(root) } else { show.parent() };
        }
    }

    let prefix = episode_prefix(path.file_stem()?.to_str()?)?;
    if parent == root {
        return Some(root);
    }
    // Loose files in the same folder may be episodes of different shows.
    // Keep a matching show's folder for its artwork, year and provider ids.
    let (folder, _) = title_and_year(parent.file_name()?.to_str()?);
    if prefix.is_empty() || normalize_key(&prefix) == normalize_key(&folder) { parent.parent() } else { Some(parent) }
}

pub(super) fn classify(walk: &mut Walked, folders: &HashMap<PathBuf, FolderKind>, read_nfo: bool, strm_files: bool) {
    let shows: HashSet<_> = walk
        .nfo_files
        .keys()
        .filter(|p| read_nfo && p.file_name().is_some_and(|s| s.eq_ignore_ascii_case("tvshow.nfo")))
        .filter_map(|p| p.parent())
        .collect();
    let mut owners = HashMap::new();
    let mut extras = Vec::new();
    for file in &mut walk.media {
        if !strm_files && is_strm(&file.path) {
            continue;
        }
        match folders.get(&file.root) {
            Some(FolderKind::Movies) => file.kind = LibraryKind::Movies,
            Some(FolderKind::Shows) => file.kind = LibraryKind::Shows,
            Some(FolderKind::Auto) => {
                file.kind = LibraryKind::Movies;
                if file.extra.is_some() {
                    extras.push(file);
                } else if let Some(root) = episode_root(&file.path, &file.root, &shows) {
                    if let Some(dir) = show_dir(&file.path, root) {
                        owners.entry(dir).or_insert_with(|| root.to_owned());
                    }
                    file.naming_root = (root != file.root).then(|| root.to_owned());
                    file.kind = LibraryKind::Shows;
                }
            }
            None => {}
        }
    }
    // Trailers often lack an episode number. Use the show's actual
    // directory, independent of whether the extra was listed first.
    for file in extras {
        let extra = file.extra.as_ref().unwrap();
        if let Some(root) = extra.owner_dir.ancestors().find_map(|dir| owners.get(dir)) {
            file.naming_root = (*root != file.root).then(|| root.clone());
            file.kind = LibraryKind::Shows;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_videos_need_a_season_and_episode_or_a_show_folder() {
        let root = Path::new("docs");
        let shows = HashSet::new();
        for movie in ["1917 (2019)", "Film - 02", "2020.09.11", "4K 3840x2160", "Chapter 2"] {
            assert_eq!(episode_root(&root.join(format!("{movie}.strm")), root, &shows), None);
        }
        for episode in ["Show S01E02", "Show 1x02", "Show Season 1 Episode 2"] {
            let path = root.join("Group").join(format!("{episode}.mkv"));
            assert_eq!(episode_root(&path, root, &shows), path.parent());
        }
        let nested = root.join("Group/Show/Season 02/01.mkv");
        assert_eq!(episode_root(&nested, root, &shows), Some(root.join("Group").as_path()));
        let marker = root.join("Group/Show");
        let path = marker.join("Pilot.mkv");
        assert_eq!(episode_root(&path, root, &shows), None);
        assert_eq!(episode_root(&path, root, &HashSet::from([marker.as_path()])), marker.parent());
    }
}
