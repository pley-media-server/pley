//! The library of movies and shows together ([`ids::MIXED`]) and the folders it is browsed by:
//! films, episodes and more folders in one, folders in folders, and one of more videos than a page
//! holds.

use serde_json::{Value, json};

use crate::model::ItemSummary;
use crate::server::{Answer, Cx, State, bad_request, json};
use crate::views::{self, ListOpts};

/// How many folders and titles one answer holds.
const PAGE: usize = 200;
/// The library's one root: every folder's key starts with it, as the server's do.
const ROOT: &str = "0";

/// A film, the folder its file is in (empty: right in the library's) and its year.
pub(crate) const FILMS: [(&str, &str, i64); 9] = [
    ("", "Kite Weather", 2014),
    ("", "The Paper Meridian", 2019),
    ("History", "Lanterns of the Old Quarter", 2015),
    ("History/Railways", "The Night Mail Runs North", 2011),
    ("Nature", "Salt and Stone", 2016),
    ("Nature", "The Long Reef", 2021),
    ("Nature/Mountains", "Above the Tree Line", 2018),
    ("Nature/Mountains", "Winter Pass", 2009),
    ("Nature/Mountains/Glaciers", "The Slowest River", 2022),
];

/// The folder of short films, [`ids::MIXED_SHORTS`] of them.
pub(crate) const SHORTS: &str = "Festival Shorts";

/// A show of one season, its episodes together in one folder: its title, that folder, its year and
/// how many episodes it has.
pub(crate) const SERIES: [(&str, &str, i64, i64); 2] =
    [("Workshop Notes", "", 2017, 2), ("Atlas of Small Islands", "Atlas of Small Islands/Season 01", 2020, 4)];

/// Which titles are right in each folder: the folder's path in the library, then the titles.
pub(crate) type Folders = Vec<(String, Vec<i64>)>;

/// GET /api/libraries/{id}/folders `?folder&offset`: one level of a mixed library.
pub(crate) fn level(cx: &Cx<'_>, state: &mut State) -> Answer {
    let id = cx.id(0)?;
    let library = crate::browse::library(cx, id)?;
    if !library.mixed {
        return Err(bad_request("only a mixed library is browsed by folder"));
    }
    let offset = crate::browse::number(cx, "offset")?.unwrap_or(0).max(0) as usize;
    let key = cx.query("folder").filter(|k| !k.is_empty()).unwrap_or(ROOT);
    let path = match key.strip_prefix(ROOT) {
        Some("") => "",
        Some(rest) if rest.starts_with('/') && rest.len() > 1 => &rest[1..],
        _ => return Err(bad_request("unknown folder")),
    };
    let catalog = cx.catalog();
    // The folders with something in them, however deep.
    let mut names: Vec<&str> = catalog.folders().iter().filter_map(|(folder, _)| below(path, folder)).collect();
    names.sort_unstable();
    names.dedup();
    let mut titles: Vec<_> = catalog
        .folders()
        .iter()
        .filter(|(folder, _)| folder == path)
        .flat_map(|(_, ids)| ids.iter().filter_map(|id| catalog.item(*id)))
        .collect();
    titles.sort_by_key(|i| i.base.sort_title.to_lowercase());
    let more = names.len() + titles.len() > offset + PAGE;
    let folders: Vec<Value> = names
        .iter()
        .skip(offset)
        .take(PAGE)
        .map(|name| json!({ "name": name, "key": format!("{key}/{name}") }))
        .collect();
    let opts = ListOpts { summaries: cx.summaries(), media: true, ..ListOpts::default() };
    let profile = state.profile(cx.caller().profile);
    let items: Vec<ItemSummary> = titles
        .into_iter()
        .skip(offset.saturating_sub(names.len()))
        .take(PAGE - folders.len())
        .map(|i| views::summary(catalog, i, profile, opts))
        .collect();
    let parent = match key.rsplit_once('/') {
        None => Value::Null,
        // The only root is the first level itself.
        Some((parent, _)) => json!(if parent == ROOT { "" } else { parent }),
    };
    Ok(json(200, &json!({ "folders": folders, "items": items, "parent": parent, "more": more })))
}

/// The folder right in `path` that `folder` is, or is somewhere in.
fn below<'a>(path: &str, folder: &'a str) -> Option<&'a str> {
    let rest = if path.is_empty() { folder } else { folder.strip_prefix(path)?.strip_prefix('/')? };
    rest.split('/').next().filter(|name| !name.is_empty())
}

/// Whether the library `id` has `item`, for the playlists with something from it.
pub(crate) fn holds(cx: &Cx<'_>, id: i64, item: i64) -> bool {
    cx.catalog().item(item).is_some_and(|i| i.base.library_id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids;

    #[test]
    fn a_level_has_the_folders_right_in_it() {
        assert_eq!(below("", "Nature/Mountains"), Some("Nature"));
        assert_eq!(below("Nature", "Nature/Mountains/Glaciers"), Some("Mountains"));
        assert_eq!(below("Nature", "Nature"), None, "not itself");
        assert_eq!(below("Nat", "Nature/Mountains"), None, "nor one whose name starts the same");
        assert_eq!(below("", ""), None);
    }

    #[test]
    fn a_level_is_longer_than_a_page() {
        assert!(ids::MIXED_SHORTS as usize > PAGE);
    }
}
