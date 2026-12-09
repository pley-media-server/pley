package app.pley.android.player.subtitles

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import app.pley.android.data.SubtitleFont

/**
 * A style being chosen while the settings keep it: each pick shows at once
 * and the next builds on it, not on the settings' answer, which comes a
 * moment later; so steps quicker than that (a remote's key held down, taps
 * in a row) all count. The settings' answers to those picks pass quietly;
 * any other value (changed elsewhere) takes over.
 */
@Stable
class StyleDraft<T> internal constructor(initial: T, private val save: State<(T) -> Unit>, private val same: (T, T) -> Boolean) {
    /** The style as last picked, or as the settings have it. */
    var value: T by mutableStateOf(initial)
        private set

    /** Picks not yet answered by the settings, oldest first. */
    private val waiting = ArrayDeque<T>()

    /** Shows [next] and saves it. */
    fun pick(next: T) {
        value = next
        waiting.addLast(next)
        save.value(next)
    }

    /** The settings say [saved]: the answer to a pick (and those before it), or a change made elsewhere. */
    internal fun saved(saved: T) {
        val answered = waiting.indexOfFirst { same(it, saved) }
        if (answered >= 0) {
            repeat(answered + 1) { waiting.removeFirst() }
        } else {
            waiting.clear()
            value = saved
        }
    }
}

/**
 * A [StyleDraft] of [saved], the style as the settings have it, saving each
 * pick with [save]; [same] says when the settings' value answers a pick.
 */
@Composable
fun <T> rememberStyleDraft(saved: T, same: (T, T) -> Boolean = { a, b -> a == b }, save: (T) -> Unit): StyleDraft<T> {
    val saving = rememberUpdatedState(save)
    val draft = remember { StyleDraft(saved, saving, same) }
    LaunchedEffect(saved) { draft.saved(saved) }
    return draft
}

/** This look with [CaptionLook.custom] as the settings would have it: any size, background, font or brightness but the default's. */
fun CaptionLook.chosen(): CaptionLook =
    copy(custom = textFraction != CaptionLook.DEFAULT_FRACTION || box || font != SubtitleFont.Sans || brightness != 1f)
