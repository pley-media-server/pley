package app.pley.android.ui.phone.library

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.pley.android.data.GridDensity
import app.pley.android.data.Loadable
import app.pley.android.data.valueOrNull
import app.pley.android.designsystem.PleyColors
import app.pley.android.designsystem.PleyPhone
import app.pley.android.designsystem.PleyShape
import app.pley.android.designsystem.icon.Icon
import app.pley.android.designsystem.icon.PleyIcons
import app.pley.android.designsystem.image.rememberImagePrefetcher
import app.pley.android.designsystem.tile.ArtworkTileModel
import app.pley.android.designsystem.tile.SkeletonState
import app.pley.android.designsystem.tile.SkeletonTile
import app.pley.android.designsystem.tile.TileKind
import app.pley.android.designsystem.tile.TileStyle
import app.pley.android.designsystem.tile.skeleton
import app.pley.android.model.LibraryFolder
import app.pley.android.screens.PleyKey
import app.pley.android.screens.library.FolderCells
import app.pley.android.screens.library.LibraryUiState
import app.pley.android.screens.library.LibraryViewModel
import app.pley.android.ui.phone.R
import app.pley.android.ui.phone.kit.EmptyState
import app.pley.android.ui.phone.kit.ErrorState
import app.pley.android.ui.phone.kit.LocalPhoneDeviceTier
import app.pley.android.ui.phone.kit.MediaCard
import app.pley.android.ui.phone.kit.PleyIconButton
import app.pley.android.ui.phone.kit.TonalButton
import app.pley.android.ui.phone.kit.rememberItemGridState
import app.pley.android.ui.phone.shell.LocalPhoneNavigator
import app.pley.android.ui.phone.theme.LocalPhoneMetrics
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlinx.coroutines.flow.distinctUntilChanged

/**
 * A mixed library's Folders tab (apps/web's FoldersTab): the folders of
 * the one open, then its titles as the Library tab shows them. In a
 * folder, a row over them says which and goes up, as Back does, to where
 * the folder it came from was left. The next page is read as the end
 * comes near.
 */
@Composable
internal fun FoldersPane(state: LibraryUiState<ArtworkTileModel>, vm: LibraryViewModel<ArtworkTileModel>, skeleton: SkeletonState) {
    val view = state.folders
    val trail = view.trail
    BackHandler(enabled = state.backGoesUp) { vm.folderUp() }
    // Each folder keeps its place while the ones in it show; gone up from, it forgets it.
    val places = rememberSaveableStateHolder()
    LaunchedEffect(trail) { trail.from?.let(places::removeState) }
    Column(Modifier.fillMaxSize()) {
        if (!trail.top) FolderPath(trail.path, onUp = { vm.folderUp() })
        val cells = view.cells.valueOrNull
        val failed = view.cells as? Loadable.Failed
        when {
            cells == null && failed != null ->
                Scrolling { ErrorState(stringResource(R.string.library_failed), failed.error, onRetry = vm::retry) }
            cells == null -> FolderSkeletons(state.density, folders = trail.top, skeleton)
            cells.size == 0 -> Scrolling {
                EmptyState(
                    title = stringResource(if (trail.top) R.string.library_empty_title else R.string.library_folder_empty_title),
                    body = stringResource(if (trail.top) R.string.library_empty_body else R.string.library_folder_empty_body),
                    icon = PleyIcons.FolderSearch,
                )
            }
            else -> places.SaveableStateProvider(trail.key.orEmpty()) {
                FolderGrid(cells, view.moreFailed, state.density, vm, skeleton)
            }
        }
    }
}

/** The way up, and the folder shown: a long path keeps its end. */
@Composable
private fun FolderPath(path: String, onUp: () -> Unit) {
    val metrics = LocalPhoneMetrics.current
    Row(
        // The button's 48 dp reaches the margin's edge.
        Modifier.fillMaxWidth().padding(start = (metrics.marginStart - 12.dp).coerceAtLeast(0.dp), end = metrics.marginEnd, top = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PleyIconButton(PleyIcons.CornerLeftUp, stringResource(R.string.admin_folders_up), onClick = onUp, modifier = Modifier.testTag(FOLDER_UP))
        Spacer(Modifier.width(4.dp))
        Text(
            path,
            style = MaterialTheme.typography.titleSmall,
            color = PleyColors.Fg,
            maxLines = 1,
            overflow = TextOverflow.StartEllipsis,
            modifier = Modifier.weight(1f).semantics { heading() },
        )
    }
}

@Composable
private fun FolderGrid(
    cells: FolderCells<ArtworkTileModel>,
    moreFailed: Boolean,
    density: GridDensity,
    vm: LibraryViewModel<ArtworkTileModel>,
    skeleton: SkeletonState,
) {
    val navigator = LocalPhoneNavigator.current
    val sizes = rememberSizes(density)
    val rows = remember(cells.folders, sizes) { cells.folders.chunked(sizes.folderColumns) }
    val grid = rememberItemGridState()
    val current = rememberUpdatedState(cells)
    LaunchedEffect(grid, vm, sizes.folderColumns) {
        // A page that came moves the end: asked again even where the grid stands still.
        snapshotFlow { (grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) to current.value.size }
            .distinctUntilChanged()
            .collect { (last, _) -> vm.showingFolder(lastCell(last, current.value.folders.size, sizes.folderColumns)) }
    }
    val images = remember(cells) { rows.map { null } + (0..<cells.titles.total).map { cells.titles[it]?.image } }
    rememberImagePrefetcher(
        state = grid,
        images = images,
        widthPx = with(LocalDensity.current) { sizes.card.roundToPx() },
        heightPx = with(LocalDensity.current) { (sizes.card / TileKind.Poster.aspectRatio).roundToPx() },
        tier = LocalPhoneDeviceTier.current,
    )
    LazyVerticalGrid(
        columns = remember(sizes) { EqualCells(sizes.columns) },
        state = grid,
        modifier = Modifier.fillMaxSize().testTag(FOLDERS_GRID),
        contentPadding = gridPadding(),
        horizontalArrangement = Arrangement.spacedBy(PleyPhone.TileGap),
        verticalArrangement = Arrangement.spacedBy(FOLDER_GAP),
    ) {
        itemsIndexed(rows, key = { _, row -> "folders/${row.first().key}" }, span = { _, _ -> GridItemSpan(maxLineSpan) }, contentType = { _, _ -> "folders" }) { at, row ->
            FolderRow(row, sizes.folderColumns, onOpen = vm::openFolder, modifier = if (at == rows.lastIndex) Modifier.padding(bottom = CARD_ROOM) else Modifier)
        }
        items(cells.titles.total, key = { cells.titles.key(it) }, contentType = { TileKind.Poster }) { at ->
            val model = cells.titles[at] ?: return@items
            MediaCard(
                model = model,
                kind = TileKind.Poster,
                onClick = { navigator.open(PleyKey.Item(model.id)) },
                onLongClick = { navigator.open(PleyKey.ItemActions(model.id)) },
                modifier = Modifier.fillMaxWidth().padding(bottom = CARD_ROOM),
            )
        }
        if (cells.more) {
            if (moreFailed) {
                item(key = "retry", span = { GridItemSpan(maxLineSpan) }, contentType = "retry") {
                    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                        TonalButton(stringResource(R.string.kit_retry), onClick = vm::moreOfFolder, icon = PleyIcons.RefreshCw)
                    }
                }
            } else {
                // To the end of the last row, and one more.
                items(sizes.columns * 2 - cells.titles.total % sizes.columns, contentType = { "skeleton" }) {
                    SkeletonTile(skeleton, TileKind.Poster, TileStyle.Phone, width = sizes.card)
                }
            }
        }
    }
}

/**
 * The last cell, as [FolderCells] counts them, of the grid's item at
 * [item]: of [folders] folders, [columns] of them are one item, a row;
 * each title after them is one.
 */
internal fun lastCell(item: Int, folders: Int, columns: Int): Int {
    val rows = (folders + columns - 1) / columns
    return if (item < rows) min(folders, (item + 1) * columns) - 1 else folders + item - rows
}

/** Folders side by side, one as tall as the other: a long name takes a second line. */
@Composable
private fun FolderRow(folders: List<LibraryFolder>, columns: Int, onOpen: (LibraryFolder) -> Unit, modifier: Modifier = Modifier) {
    Row(modifier.fillMaxWidth().height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(PleyPhone.TileGap)) {
        for (folder in folders) {
            Row(
                Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .clip(PleyShape.Card)
                    .background(PleyColors.Surface)
                    .clickable(role = Role.Button) { onOpen(folder) }
                    .heightIn(min = FOLDER_HEIGHT)
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(PleyIcons.Folder, contentDescription = null, size = 22.dp, tint = PleyColors.AccentBright)
                Spacer(Modifier.width(12.dp))
                Text(folder.name, style = MaterialTheme.typography.titleSmall, color = PleyColors.Fg, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        repeat(columns - folders.size) { Spacer(Modifier.weight(1f)) }
    }
}

/** Nothing of the folder is known yet: posters, under [folders] at the library's top, which starts with them. */
@Composable
private fun FolderSkeletons(density: GridDensity, folders: Boolean, skeleton: SkeletonState) {
    val sizes = rememberSizes(density)
    LazyVerticalGrid(
        columns = remember(sizes) { EqualCells(sizes.columns) },
        modifier = Modifier.fillMaxSize(),
        contentPadding = gridPadding(),
        horizontalArrangement = Arrangement.spacedBy(PleyPhone.TileGap),
        verticalArrangement = Arrangement.spacedBy(FOLDER_GAP),
        userScrollEnabled = false,
    ) {
        if (folders) {
            items(3, span = { GridItemSpan(maxLineSpan) }) {
                Row(horizontalArrangement = Arrangement.spacedBy(PleyPhone.TileGap)) {
                    repeat(sizes.folderColumns) { Box(Modifier.weight(1f).height(FOLDER_HEIGHT).skeleton(skeleton, PleyShape.Card)) }
                }
            }
        }
        items(12) { SkeletonTile(skeleton, TileKind.Poster, TileStyle.Phone, Modifier.padding(bottom = CARD_ROOM), width = sizes.card) }
    }
}

@Composable
private fun gridPadding(): PaddingValues {
    val metrics = LocalPhoneMetrics.current
    return PaddingValues(start = metrics.marginStart, end = metrics.marginEnd, top = 12.dp, bottom = 24.dp)
}

/** The posters of the Library tab, and folders of at least [FOLDER_MIN], two across at least. */
private data class Sizes(val columns: Int, val card: Dp, val folderColumns: Int)

@Composable
private fun rememberSizes(density: GridDensity): Sizes {
    val metrics = LocalPhoneMetrics.current
    val available = metrics.contentWidth - metrics.margin * 2
    return remember(density, available) {
        val columns = libraryColumns(density, TileKind.Poster, available)
        Sizes(
            columns = columns,
            card = cellWidth(columns, available),
            folderColumns = max(2, floor((available + PleyPhone.TileGap) / (FOLDER_MIN + PleyPhone.TileGap)).toInt()),
        )
    }
}

private val FOLDER_MIN = 200.dp
private val FOLDER_HEIGHT = 56.dp

/** Between two rows of folders. */
private val FOLDER_GAP = 12.dp

/** What a row of cards keeps under it besides, for the Library tab's 16 dp between two. */
private val CARD_ROOM = 4.dp

internal const val FOLDERS_GRID = "pley.library.folders"
internal const val FOLDER_UP = "pley.library.folders.up"
