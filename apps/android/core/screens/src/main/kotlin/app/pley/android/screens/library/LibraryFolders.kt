package app.pley.android.screens.library

import app.pley.android.data.Loadable
import app.pley.android.model.LibraryFolder

/**
 * Where a mixed library's Folders tab is: the folders opened one in
 * another, the outermost first, none at the library's top. The keys are the
 * server's own; the app opens the ones it was given and makes none.
 */
data class FolderTrail(
    val open: List<LibraryFolder> = emptyList(),
    /** The key of the folder just gone up from, which the tab comes back to; `null` in a folder just opened. */
    val from: String? = null,
) {
    /** The folder shown, as the server knows it; `null` at the library's top. */
    val key: String? get() = open.lastOrNull()?.key

    val top: Boolean get() = open.isEmpty()

    /**
     * Where the tab is, in words: "Nature / Oceans". A key starts with which
     * of the library's own folders it is in, which is no name: one of those
     * is called by its own.
     */
    val path: String
        get() {
            val shown = open.lastOrNull() ?: return ""
            return shown.key.split('/').drop(1).joinToString(" / ").ifEmpty { shown.name }
        }

    fun into(folder: LibraryFolder): FolderTrail = FolderTrail(open + folder)

    /** Up a folder, to the one it came from; `null` at the top, where Back does what it does on the other tabs. */
    fun up(): FolderTrail? = if (top) null else FolderTrail(open.dropLast(1), from = key)
}

/**
 * What a folder shows, a cell each: its folders first, then its titles, as
 * far as they are read ([more]: the server has further ones).
 */
data class FolderCells<T : Any>(
    val folders: List<LibraryFolder>,
    val titles: GridCells<T>,
    val more: Boolean,
) {
    val size: Int get() = folders.size + titles.total

    /** The folder at [position]; `null` where a title is. */
    fun folderAt(position: Int): LibraryFolder? = folders.getOrNull(position)

    /** The title at [position]; `null` where a folder is. */
    fun titleAt(position: Int): T? = titles[position - folders.size]

    /** The item id of the title at [position], or -1. */
    fun idAt(position: Int): Long = titles.idAt(position - folders.size)

    /** Where the title of [itemId] is, or -1. */
    fun positionOf(itemId: Long): Int = titles.positionOf(itemId).let { if (it < 0) -1 else it + folders.size }

    /** The cell the folder opens on: the folder gone up from ([FolderTrail.from]), else the first. */
    fun landing(trail: FolderTrail): Int = folders.indexOfFirst { it.key == trail.from }.coerceAtLeast(0)

    /** The end is near enough to [position], the last cell on screen, for the next page to be read. */
    fun wantsMore(position: Int): Boolean = more && position >= size - AHEAD

    companion object {
        /** Cells before the end at which the next page is asked for: some rows ahead of the largest grid. */
        const val AHEAD = 40
    }
}

/** The Folders tab: where it is, and what is there. */
data class FoldersView<T : Any>(
    val trail: FolderTrail = FolderTrail(),
    val cells: Loadable<FolderCells<T>> = Loadable.Loading,
    /** The next page didn't come: it waits for Retry, rather than be asked for at each scroll. */
    val moreFailed: Boolean = false,
)
