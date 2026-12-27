package app.pley.android.ui.tv.library

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import app.pley.android.data.Loadable
import app.pley.android.data.valueOrNull
import app.pley.android.designsystem.PleyColors
import app.pley.android.designsystem.PleyTv
import app.pley.android.designsystem.PleyType
import app.pley.android.designsystem.TvSafeArea
import app.pley.android.designsystem.icon.PleyIcons
import app.pley.android.designsystem.tile.ArtworkTileModel
import app.pley.android.designsystem.tile.SkeletonState
import app.pley.android.designsystem.tile.TileKind
import app.pley.android.screens.PleyKey
import app.pley.android.screens.library.FolderCells
import app.pley.android.screens.library.FoldersView
import app.pley.android.screens.library.LibraryUiState
import app.pley.android.screens.library.LibraryViewModel
import app.pley.android.ui.tv.R
import app.pley.android.ui.tv.item.tileActions
import app.pley.android.ui.tv.kit.FocusMemory
import app.pley.android.ui.tv.kit.LocalTvRailFocus
import app.pley.android.ui.tv.kit.TvRailFocus
import app.pley.android.ui.tv.kit.TvSeeAllTile
import app.pley.android.ui.tv.kit.focusSlot
import app.pley.android.ui.tv.kit.rememberedFocus
import app.pley.android.ui.tv.shell.LocalTvNavigator
import app.pley.android.ui.tv.shell.failedBody
import app.pley.android.ui.tv.shell.failedTitle
import kotlinx.coroutines.flow.distinctUntilChanged

/**
 * A mixed library's Folders tab (the web's FoldersTab): the folders of the
 * one open, then its titles, in the Library tab's grid. In a folder, a
 * chip over the grid goes up, as Back does, beside where the tab is. A
 * folder opens on its first cell; going up lands on the folder it came
 * from, where the grid was left. [focus] is the open folder's own.
 */
@Composable
internal fun TvFoldersTab(
    state: LibraryUiState<ArtworkTileModel>,
    vm: LibraryViewModel<ArtworkTileModel>,
    memory: FocusMemory,
    skeleton: SkeletonState,
    initial: Boolean,
    focus: TvGridFocus,
    tabFocus: FocusRequester,
    contentFocus: FocusRequester,
) {
    val view = state.folders
    val trail = view.trail
    val up = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }
    val places = rememberSaveableStateHolder()
    LaunchedEffect(trail) { trail.from?.let(places::removeState) }
    Column(Modifier.fillMaxSize().onFocusChanged { focused = it.hasFocus }) {
        Spacer(Modifier.height(ChipsTop))
        if (!trail.top) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(start = PleyTv.Gutter, end = TvSafeArea.Horizontal)
                    .height(ChipHeight)
                    .focusRequester(contentFocus)
                    .upTo(tabFocus),
                horizontalArrangement = Arrangement.spacedBy(PleyTv.TileGap),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TvChip(
                    label = stringResource(R.string.tv_drive_up),
                    icon = PleyIcons.CornerLeftUp,
                    onClick = { vm.folderUp() },
                    modifier = Modifier.focusRequester(up).rememberedFocus(memory, "chip/up").testTag(TV_FOLDER_UP),
                )
                BasicText(
                    trail.path,
                    style = PleyType.Tv.Label.copy(color = PleyColors.Fg),
                    maxLines = 1,
                    // A long path keeps its end, the folder shown.
                    overflow = TextOverflow.StartEllipsis,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
            }
            Spacer(Modifier.height(GridTop - ChipsTop - ChipHeight - TileRoom))
        }
        places.SaveableStateProvider(trail.key.orEmpty()) {
            val above = if (trail.top) tabFocus else up
            TvFolder(
                view = view,
                vm = vm,
                memory = memory,
                skeleton = skeleton,
                initial = initial,
                // Read as the folder is first composed, before the one that had focus goes.
                follows = focused,
                focus = focus,
                above = above,
                modifier = (if (trail.top) Modifier.focusRequester(contentFocus) else Modifier).upTo(above),
            )
        }
    }
}

/** One folder's cells. [follows]: focus was in the tab as the folder came, and goes to it. */
@Composable
private fun TvFolder(
    view: FoldersView<ArtworkTileModel>,
    vm: LibraryViewModel<ArtworkTileModel>,
    memory: FocusMemory,
    skeleton: SkeletonState,
    initial: Boolean,
    follows: Boolean,
    focus: TvGridFocus,
    above: FocusRequester,
    modifier: Modifier,
) {
    val cells = view.cells.valueOrNull
    val failed = view.cells as? Loadable.Failed
    val rail = LocalTvRailFocus.current
    val held = remember { HeldFocus(follows) }
    // As the folder's cells take the wells' place, or a message does: they have focus if those did.
    val takes = remember(cells == null) { held.here }
    Box(Modifier.fillMaxSize().onFocusChanged { held.changed(it.hasFocus) }) {
        when {
            cells == null && failed != null -> TvMessage(
                title = failedTitle(failed.error, stringResource(R.string.tv_library_failed)),
                body = failedBody(failed.error),
                action = stringResource(R.string.tv_library_retry),
                onAction = vm::retry,
                top = PleyTv.TileGap,
            )
            cells == null -> {
                // A state of its own: this short, it would lose the place the folder was left at.
                val grid = rememberLazyGridState()
                LaunchedEffect(Unit) { if (takes) focus.land(grid, 0, rail) }
                TvPosterGrid(
                    total = WELLS,
                    tileAt = { null },
                    keyAt = { it },
                    kind = TileKind.LibraryGrid,
                    onOpen = { _, _ -> },
                    memory = memory,
                    memoryPrefix = MEMORY,
                    skeleton = skeleton,
                    state = grid,
                    focus = focus,
                    initialFocus = initial && !takes,
                    modifier = modifier.fillMaxSize(),
                )
            }
            cells.size == 0 -> TvMessage(
                title = stringResource(if (view.trail.top) R.string.tv_library_empty_title else R.string.tv_drive_empty_title),
                body = stringResource(if (view.trail.top) R.string.tv_library_empty_body else R.string.tv_drive_empty_body),
                top = PleyTv.TileGap,
                takeFocus = takes || initial,
                focusInstead = above,
            )
            else -> TvFolderGrid(view, cells, vm, memory, skeleton, initial, takes, focus, modifier)
        }
    }
}

@Composable
private fun TvFolderGrid(
    view: FoldersView<ArtworkTileModel>,
    cells: FolderCells<ArtworkTileModel>,
    vm: LibraryViewModel<ArtworkTileModel>,
    memory: FocusMemory,
    skeleton: SkeletonState,
    initial: Boolean,
    takes: Boolean,
    focus: TvGridFocus,
    modifier: Modifier,
) {
    val navigator = LocalTvNavigator.current
    val actions = tileActions()
    val grid = rememberTvGridState()
    val columns = tvGridColumns(TileKind.LibraryGrid)
    val current by rememberUpdatedState(cells)
    // While more is to come, wells to the end of the row; once a page didn't come, Retry in their place.
    val total = if (cells.more && !view.moreFailed) (cells.size / columns + 1) * columns else cells.size
    val end = if (view.moreFailed) total + 1 else total
    // The cell with focus may go as cells come: focus stays at its place, or at the last one.
    val rail = LocalTvRailFocus.current
    val held = remember { HeldFocus(takes) }
    val holds = remember(end, view.moreFailed) { held.here }
    // Until focus has been here, its place is the folder gone up from.
    val rises = remember(end, view.moreFailed) { view.trail.from != null && !held.arrived }
    LaunchedEffect(end, view.moreFailed) {
        if (!holds) return@LaunchedEffect
        val at = if (rises) cells.landing(view.trail) else focus.focused
        focus.land(grid, at.coerceIn(0, end - 1), rail)
    }
    LaunchedEffect(focus, vm) {
        // A page that came moves the end: asked again even where focus stands still.
        snapshotFlow { focus.focused to current.size }.distinctUntilChanged().collect { (at, _) -> vm.showingFolder(at) }
    }
    TvPosterGrid(
        total = total,
        tileAt = cells::titleAt,
        folderAt = cells::folderAt,
        // By position, as the Library tab's.
        keyAt = { it },
        kind = TileKind.LibraryGrid,
        onOpen = { _, tile -> navigator.open(PleyKey.Item(tile.id)) },
        onFolder = vm::openFolder,
        onActions = { tile -> actions.open(tile.id, continueWatching = false) },
        memory = memory,
        memoryPrefix = MEMORY,
        skeleton = skeleton,
        state = grid,
        focus = focus,
        initialFocus = initial && !takes,
        columns = columns,
        footer = if (!view.moreFailed) {
            null
        } else {
            {
                item(key = RETRY, contentType = RETRY) {
                    TvSeeAllTile(
                        kind = TileKind.LibraryGrid,
                        label = stringResource(R.string.tv_library_retry),
                        icon = PleyIcons.RefreshCw,
                        onClick = vm::moreOfFolder,
                        modifier = Modifier.onFocusChanged { if (it.hasFocus) focus.focused = total },
                        focusModifier = Modifier.focusSlot(focus.slots, total).rememberedFocus(memory, "$MEMORY/$RETRY"),
                    )
                }
            }
        },
        modifier = modifier.fillMaxSize().onFocusChanged { held.changed(it.hasFocus) },
    )
}

/**
 * Whether focus is in a part of the tab, or [coming] to it as it is first
 * composed. A new element first says it has none, and what takes its place
 * can come before focus does (a folder read while its wells are drawn):
 * until focus has [arrived], that doesn't count.
 */
private class HeldFocus(coming: Boolean) {
    var here by mutableStateOf(coming)
        private set
    var arrived = false
        private set

    fun changed(hasFocus: Boolean) {
        if (hasFocus) arrived = true
        if (arrived) here = hasFocus
    }
}

/**
 * Gives the cell at [position] focus once it is laid out, scrolled to when
 * the grid shows others; not once someone has moved it to the [rail].
 */
private suspend fun TvGridFocus.land(grid: LazyGridState, position: Int, rail: TvRailFocus?) {
    repeat(LAND_FRAMES) {
        withFrameNanos { }
        if (rail?.keepsFocus == true) return
        val info = grid.layoutInfo
        if (info.visibleItemsInfo.any { it.index == position }) {
            if (focus(position)) return
        } else if (position < info.totalItemsCount && info.visibleItemsInfo.isNotEmpty()) {
            grid.scrollToItem(position)
        }
    }
}

/** The grid's cells in the page's focus memory. */
private const val MEMORY = "folders"
private const val RETRY = "retry"

/** Three rows of wells while a folder is read. */
private const val WELLS = 21

/** How many frames a cell has to be laid out in and take focus. */
private const val LAND_FRAMES = 10

internal const val TV_FOLDER_UP = "pley.tv.library.folders.up"
