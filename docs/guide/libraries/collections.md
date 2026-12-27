# Collections and Home rows

A collection groups movies or shows from one library, such as a movie series or
movies for winter. Administrators make collections in the web and desktop apps,
and choose which ones are rows on Home and in each library. Everyone sees the
same ones, minus the titles their profile can't open.

A list for yourself alone is a [playlist](../watch/lists.md). Music and audiobook
libraries don't have collections.

## Collections Pley makes

| Collection | What's in it |
|---|---|
| A movie series | Movies that TMDB puts together, once two of them are in the library. Needs [a TMDB key](metadata.md#add-a-tmdb-api-key) |
| **Recently Added**, or **Recently Added Shows** | What came in last |
| **Recently Released** | The newest releases |
| **Top Rated** | The best rated titles |
| **Top Unwatched** | The best rated titles that you haven't watched |

The last four are in every movie and TV library, with up to 100 titles each. All
but Top Unwatched are rows on the library's **Recommended** tab, and Recently
Added is on Home too.

![The Collections tab of a movie library, with Pley's own collections under Highlights and others below](../../images/guide/collections.webp)

## Make a collection by hand

1. Open the library and its **Collections** tab, then choose **New collection**.
2. Type a **Title** and, if you like, a **Summary**. Choose a **Category**.
3. To give it a row, turn on **Show on the library's Recommended tab** or **Show
   on Home**.
4. Choose **Create**.

To add a title, open its page and choose **More actions → Add to collection…**, or
right-click its poster. You can start a new collection there too.

The icons beside **Play** on the collection's page change it:

- **Edit collection** has the same fields, and an **Order**: by release date, by
  title or custom.
- **Change poster** draws one from the titles' posters or from an icon and a
  color, or takes your own picture.
- **Reorder and remove** lets you arrange the titles yourself and take some out.
- **Delete collection** removes the group. Its titles stay in the library.

## Make a smart collection

A smart collection follows filters, so new titles join it by themselves.

1. Open the library's **Library** tab.
2. Choose at least one filter: watched or unwatched, genre, year, resolution or
   dynamic range. Then choose how to sort.
3. Choose **Save as…** and type a **Title**.
4. Choose **Smart collection** and choose **Save**.

For example, **Unwatched** and the genre Comedy, sorted by rating, shows each
person the best comedies they haven't seen. To change the filters later, make a
new smart collection and delete the old one.

## Turn off collections from TMDB

Do this if a tool such as [Kometa](../integrations/kometa.md) makes collections of
your movie series. Otherwise you have each of them twice.

1. In **Settings → Libraries**, choose **More actions → Edit** on the library.
2. Turn off **Make collections from TMDB** and save.
3. Confirm. This deletes the library's collections from TMDB, with any changes you
   made to them.

If you only delete one of these collections, it comes back the next time Pley
refreshes its movies.

## Sort collections into categories

The **Collections** tab groups collections under headings such as **Highlights**
and **Box sets**. Choose **Categories** there to add headings of your own, and to
rename, reorder or delete them. Pley's own can only be reordered. All of them are
the same in every library. The collections of a category you delete move to
**Other**.

## Choose the rows on Home

1. At the foot of Home, choose **Arrange Home**.
2. Drag the rows into order, or use the arrows. The cross takes a row off.

   ![The window that arranges Home, with a list of rows to drag, move or take off](../../images/guide/home-rows.webp)

3. Choose **Done**. Changes are saved as you make them, for everyone.

To add a row, open a collection, choose **Edit collection** and turn on **Show on
Home**. Collections with the same title in several libraries share one row.
**Recently Added** has a row for each library. A row shows up to 30 titles.

**Continue Watching**, **Continue Listening** and **My List** always come first.
The rows of new music and audiobooks can be moved but not taken off.

## Choose the rows in a library

1. Open the library's **Recommended** tab and choose **Arrange rows**.
2. Drag the rows into order, or take them off with the cross.
3. To add one, pick it under **Choose a collection** and choose **Add a row**.
4. Choose **Done**.

**Restore Pley's** brings back the collections Pley made if you deleted them.

## If it doesn't work

- **A movie series has no collection.** The library needs two of its movies, and
  Pley needs a TMDB key.
- **A row doesn't appear for someone.** It holds nothing that person may watch, so
  Pley hides it.
- **Save as… is missing.** Choose a filter first.
- **A smart collection can't be reordered.** It keeps the order you saved it with.
