package app.pley.android.ui.phone.item

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import app.pley.android.common.errorSentence
import app.pley.android.designsystem.PleyColors
import app.pley.android.designsystem.icon.PleyIcon
import app.pley.android.designsystem.icon.PleyIcons
import app.pley.android.designsystem.text.asString
import app.pley.android.designsystem.text.formatWords
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.model.format.formatBytes
import app.pley.android.screens.Navigator
import app.pley.android.screens.PleyKey
import app.pley.android.screens.item.DeleteConfirmation
import app.pley.android.screens.item.ItemAction
import app.pley.android.screens.item.ItemActionsUiState
import app.pley.android.screens.item.ItemActionsViewModel
import app.pley.android.screens.item.ItemEvent
import app.pley.android.screens.item.destination
import app.pley.android.ui.phone.R
import app.pley.android.ui.phone.kit.DelayedSpinner
import app.pley.android.ui.phone.kit.PleyAlertDialog
import app.pley.android.ui.phone.kit.SheetAction
import app.pley.android.ui.phone.remote.CastTarget
import app.pley.android.ui.phone.remote.LocalPlayOn
import app.pley.android.ui.phone.remote.canPlayOn
import app.pley.android.ui.phone.shell.LocalPhoneNavigator
import app.pley.android.ui.phone.shell.LocalPhoneShell
import app.pley.android.ui.phone.shell.PhoneNavigation

/**
 * An item's action sheet (PleyKey.ItemActions; design spec §3.4): its
 * name, then Play or Resume, From start, Play on… (while another device
 * takes titles), the watched mark, Remove from Continue Watching (from
 * that row), My List, Add to playlist, and Go to show or season. Choosing
 * one closes the sheet; the action carries on after it. Last, for an
 * administrator who manages the server, Delete… deletes a movie, a season
 * or an episode, files included: asked first, with a box to remove it from
 * Radarr or Sonarr too where one is connected, the sheet stays while the
 * server works, then closes and leaves the title's page.
 */
@Composable
internal fun ItemActionsSheet(itemId: Long, continueWatching: Boolean = false) {
    val model: ItemActionsViewModel = viewModel(factory = ItemActionsViewModel.factory(itemId, continueWatching))
    val state by model.state.collectAsStateWithLifecycle()
    val navigator = LocalPhoneNavigator.current
    val shell = LocalPhoneShell.current
    val resources = LocalResources.current
    val deleting by model.deleting.collectAsStateWithLifecycle()
    val confirmation by model.confirmation.collectAsStateWithLifecycle()
    LaunchedEffect(model) {
        model.events.collect { event ->
            when (event) {
                ItemEvent.NothingToPlay -> shell.toasts.show(resources.getString(R.string.item_nothing_to_play))
                is ItemEvent.Failed -> shell.report(event.error)
            }
        }
    }
    LaunchedEffect(model) {
        model.deleted.collect { item ->
            shell.toasts.show(resources.getString(R.string.item_deleted, item.title))
            navigator.back()
            // Its page, under the sheet, shows a title that's gone (lists lose it with the server's scan).
            if (navigator.shows(PleyKey.Item(item.id))) navigator.back()
        }
    }
    Column(Modifier.fillMaxWidth().testTag(ITEM_ACTIONS)) {
        when (val s = state) {
            ItemActionsUiState.Loading -> Box(Modifier.fillMaxWidth().height(160.dp), contentAlignment = Alignment.Center) {
                DelayedSpinner(stringResource(R.string.item_loading))
            }
            is ItemActionsUiState.Failed -> Text(
                errorSentence(s.error).asString(),
                style = MaterialTheme.typography.bodyMedium,
                color = PleyColors.DangerText,
                modifier = Modifier.padding(24.dp),
            )
            is ItemActionsUiState.Ready -> {
                Text(
                    s.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = PleyColors.Fg,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 4.dp),
                )
                if (s.subtitle.isNotEmpty()) {
                    Text(
                        s.subtitle,
                        style = MaterialTheme.typography.bodyMedium,
                        color = PleyColors.Muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = 24.dp),
                    )
                }
                Box(Modifier.height(8.dp))
                val row: @Composable (ItemAction) -> Unit = { action ->
                    val (label, icon) = actionLook(action)
                    SheetAction(
                        label = label,
                        icon = icon,
                        onClick = {
                            val handled = model.perform(action)
                            val next = if (handled) null else destination(action, s.item)
                            navigator.back()
                            next?.let(navigator::open)
                        },
                    )
                }
                // Play on… after the ways to play it here (a track's, an album's: opening its page).
                val playOn = LocalPlayOn.current
                val playing = s.actions.takeWhile { it in PLAY_ACTIONS }
                playing.forEach { row(it) }
                CastTarget.of(s.item)?.takeIf { canPlayOn(it) }?.let { cast ->
                    SheetAction(
                        label = stringResource(R.string.play_on),
                        icon = PleyIcons.Cast,
                        onClick = {
                            navigator.back()
                            playOn?.playOn(cast)
                        },
                        modifier = Modifier.testTag(ITEM_ACTIONS_PLAY_ON),
                    )
                }
                s.actions.drop(playing.size).forEach { row(it) }
                if (s.deletable) {
                    SheetAction(
                        label = stringResource(R.string.item_action_delete),
                        icon = PleyIcons.Trash2,
                        danger = true,
                        enabled = !deleting,
                        trailing = if (deleting) {
                            { DelayedSpinner(stringResource(R.string.item_deleting), size = 20.dp) }
                        } else {
                            null
                        },
                        onClick = model::confirmDelete,
                        modifier = Modifier.testTag(ITEM_ACTIONS_DELETE),
                    )
                }
                confirmation?.takeIf { s.deletable }?.let { open ->
                    DeleteDialog(
                        s.item,
                        open,
                        deleting = deleting,
                        onConfirm = model::delete,
                        onDismiss = model::dismissDelete,
                    )
                }
            }
        }
    }
}

/**
 * Asks before deleting [item], as the web does: how many files and how much
 * go, who deletes them where the server's settings let either (Radarr or
 * Sonarr, to its recycle bin, first; a way that can't is shown, with why),
 * and where the service has the title, whether it is unmonitored there (the
 * default), removed, or left as it is. A refusal that changed nothing shows
 * here, for another choice; Delete waits while nobody can delete it.
 */
@Composable
private fun DeleteDialog(
    item: ItemSummary,
    confirmation: DeleteConfirmation,
    deleting: Boolean,
    onConfirm: (by: String, inArr: String) -> Unit,
    onDismiss: () -> Unit,
) {
    val title = when (item.kind) {
        ItemKind.Movie -> stringResource(R.string.item_delete_movie_title)
        ItemKind.Show -> stringResource(R.string.item_delete_show_title)
        ItemKind.Season -> stringResource(R.string.item_delete_season_title)
        else -> stringResource(R.string.item_delete_episode_title)
    }
    val plan = confirmation.plan
    var chosen by rememberSaveable { mutableStateOf<String?>(null) }
    var inArr by rememberSaveable { mutableStateOf("unmonitor") }
    val by = chosen?.takeIf { c -> plan?.ways?.any { it.by == c && it.able } == true } ?: confirmation.firstAble
    val service = when (plan?.service) {
        "radarr" -> "Radarr"
        "sonarr" -> "Sonarr"
        else -> null
    }
    PleyAlertDialog(
        onDismissRequest = { if (!deleting) onDismiss() },
        confirmButton = {
            TextButton(
                onClick = { by?.let { onConfirm(it, inArr) } },
                enabled = by != null && !deleting,
                colors = ButtonDefaults.textButtonColors(contentColor = PleyColors.DangerText, disabledContentColor = PleyColors.Disabled),
                modifier = Modifier.testTag(ITEM_DELETE_CONFIRM),
            ) {
                if (deleting) {
                    DelayedSpinner(stringResource(R.string.item_deleting), size = 20.dp)
                } else {
                    Text(stringResource(R.string.item_delete_confirm), style = MaterialTheme.typography.labelLarge)
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !deleting, colors = ButtonDefaults.textButtonColors(contentColor = PleyColors.Fg)) {
                Text(stringResource(R.string.kit_cancel), style = MaterialTheme.typography.labelLarge)
            }
        },
        title = { Text(title, style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                val words = formatWords()
                Text(
                    if (plan == null) {
                        item.title
                    } else {
                        val size = pluralStringResource(R.plurals.item_delete_size, plan.files, plan.files, formatBytes(plan.bytes, words))
                        "${item.title} · $size"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = PleyColors.Fg,
                )
                val failed = confirmation.failed
                when {
                    failed != null -> DeleteNotice(failed.message.orEmpty())
                    plan == null -> Box(Modifier.fillMaxWidth().height(96.dp), contentAlignment = Alignment.Center) {
                        DelayedSpinner(stringResource(R.string.item_loading))
                    }
                    else -> {
                        val ways = plan.ways
                        val serviceWhy = plan.serviceWhy
                        if (ways.size > 1) {
                            DeleteHeading(stringResource(R.string.item_delete_with))
                            ways.forEach { way ->
                                DeleteChoice(
                                    label = if (way.by == "arr") service.orEmpty() else "Pley",
                                    hint = if (way.able) {
                                        stringResource(if (way.by == "arr") R.string.item_delete_by_arr_hint else R.string.item_delete_by_pley_hint)
                                    } else {
                                        way.why.orEmpty().capitalized()
                                    },
                                    selected = by == way.by,
                                    enabled = way.able && !deleting,
                                    onClick = { chosen = way.by },
                                    modifier = Modifier.testTag("$ITEM_DELETE_BY.${way.by}"),
                                )
                            }
                        } else {
                            ways.singleOrNull()?.takeIf { it.able }?.let { way ->
                                Text(
                                    if (way.by == "arr") stringResource(R.string.item_delete_only_arr, service.orEmpty()) else stringResource(R.string.item_delete_only_pley),
                                    style = MaterialTheme.typography.bodyMedium,
                                    modifier = Modifier.padding(top = 12.dp),
                                )
                            }
                        }
                        if (ways.none { it.able }) {
                            DeleteNotice(ways.singleOrNull()?.why?.capitalized() ?: stringResource(R.string.item_delete_no_way))
                        }
                        if (service != null && plan.inService) {
                            DeleteHeading(stringResource(R.string.item_delete_in_service, service))
                            listOf("unmonitor", "remove", "keep").forEach { choice ->
                                DeleteChoice(
                                    label = stringResource(
                                        when (choice) {
                                            "unmonitor" -> R.string.item_delete_unmonitor
                                            "remove" -> R.string.item_delete_remove
                                            else -> R.string.item_delete_keep
                                        },
                                    ),
                                    hint = when (choice) {
                                        "unmonitor" -> stringResource(R.string.item_delete_unmonitor_hint, service)
                                        "remove" -> stringResource(
                                            if (plan.service == "radarr") R.string.item_delete_remove_radarr_hint else R.string.item_delete_remove_sonarr_hint,
                                        )
                                        else -> stringResource(R.string.item_delete_keep_hint, service)
                                    },
                                    selected = inArr == choice,
                                    enabled = !deleting,
                                    onClick = { inArr = choice },
                                    modifier = Modifier.testTag("$ITEM_DELETE_IN_ARR.$choice"),
                                )
                            }
                        } else if (service != null && serviceWhy != null && ways.any { it.able } && ways.none { it.by == "arr" }) {
                            Text(serviceWhy.capitalized(), style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(top = 12.dp))
                        }
                    }
                }
                confirmation.refusal?.let { DeleteNotice(stringResource(R.string.item_delete_nothing, it)) }
            }
        },
    )
}

/** A heading over the confirmation's choices. */
@Composable
private fun DeleteHeading(words: String) {
    Text(words, style = MaterialTheme.typography.titleSmall, color = PleyColors.Fg, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
}

/** One of the confirmation's choices, with its [hint] under it; screen readers hear a radio button. */
@Composable
private fun DeleteChoice(label: String, hint: String, selected: Boolean, enabled: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(
            selected = selected,
            onClick = null,
            enabled = enabled,
            colors = RadioButtonDefaults.colors(
                selectedColor = PleyColors.Accent,
                unselectedColor = PleyColors.Control,
                disabledSelectedColor = PleyColors.Disabled,
                disabledUnselectedColor = PleyColors.Disabled,
            ),
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(label, style = MaterialTheme.typography.bodyLarge, color = if (enabled) PleyColors.Fg else PleyColors.Disabled)
            Text(hint, style = MaterialTheme.typography.bodyMedium, color = PleyColors.Muted)
        }
    }
}

/** Why something can't be, or wasn't, in the theme's danger words. */
@Composable
private fun DeleteNotice(words: String) {
    Text(
        words,
        style = MaterialTheme.typography.bodyMedium,
        color = PleyColors.DangerText,
        modifier = Modifier.padding(top = 12.dp).testTag(ITEM_DELETE_NOTICE),
    )
}

/** The server's words start lowercase, to be put in a sentence: shown alone, they start with a capital. */
private fun String.capitalized(): String = replaceFirstChar { it.uppercaseChar() }

/** Whether the phone's current tab shows [key] on top. */
private fun Navigator.shows(key: PleyKey): Boolean = (this as? PhoneNavigation)?.stack()?.lastOrNull() == key

/** An action's words and icon. */
@Composable
private fun actionLook(action: ItemAction): Pair<String, PleyIcon> = when (action) {
    ItemAction.Play -> stringResource(R.string.item_action_play) to PleyIcons.Play
    ItemAction.Resume -> stringResource(R.string.item_action_resume) to PleyIcons.Play
    ItemAction.FromStart -> stringResource(R.string.item_action_from_start) to PleyIcons.RotateCcw
    ItemAction.MarkWatched -> stringResource(R.string.item_action_mark_watched) to PleyIcons.Eye
    ItemAction.MarkUnwatched -> stringResource(R.string.item_action_mark_unwatched) to PleyIcons.EyeOff
    ItemAction.RemoveFromContinueWatching -> stringResource(R.string.item_action_remove_from_continue_watching) to PleyIcons.X
    ItemAction.AddToMyList -> stringResource(R.string.item_action_add_to_my_list) to PleyIcons.BookmarkPlus
    ItemAction.RemoveFromMyList -> stringResource(R.string.item_action_remove_from_my_list) to PleyIcons.BookmarkMinus
    ItemAction.AddToPlaylist -> stringResource(R.string.item_action_add_to_playlist) to PleyIcons.ListPlus
    ItemAction.GoToShow -> stringResource(R.string.item_action_go_to_show) to PleyIcons.Tv
    ItemAction.GoToSeason -> stringResource(R.string.item_action_go_to_season) to PleyIcons.Layers
    ItemAction.Open -> stringResource(R.string.item_action_open) to PleyIcons.ArrowRight
}

/** What plays the item here, which Play on… follows. */
private val PLAY_ACTIONS = setOf(ItemAction.Play, ItemAction.Resume, ItemAction.FromStart, ItemAction.Open)

internal const val ITEM_ACTIONS = "pley.item.actions"
internal const val ITEM_ACTIONS_PLAY_ON = "pley.item.actions.play_on"
internal const val ITEM_ACTIONS_DELETE = "pley.item.actions.delete"
internal const val ITEM_DELETE_CONFIRM = "pley.item.delete.confirm"
internal const val ITEM_DELETE_BY = "pley.item.delete.by"
internal const val ITEM_DELETE_IN_ARR = "pley.item.delete.in_arr"
internal const val ITEM_DELETE_NOTICE = "pley.item.delete.notice"
