package app.pley.android.downloads

import app.pley.android.model.ItemKind
import app.pley.android.model.Marker
import java.util.concurrent.ConcurrentHashMap

/**
 * When a download played here counts as watched, as on the server
 * (apps/server/src/catalog.rs, `finished_from` and `record_progress`), and
 * the plays that got there: its ending played again after that is still the
 * same play.
 */
internal class FinishedPlays(private val clock: () -> Long) {
    /** When each was finished. */
    private val finishes = ConcurrentHashMap<Key, Long>()

    /** What a report says of its download: [again] when its ending plays again after it was finished. */
    data class Said(val watched: Boolean, val again: Boolean)

    /** [positionMs] of [durationMs] reported of [key], a [kind] with these [credits]. */
    fun report(key: Key, kind: ItemKind?, positionMs: Long, durationMs: Long?, credits: Marker?): Said {
        val from = finishedFrom(kind, durationMs, credits)
        if (durationMs == null || from == null) return Said(watched = false, again = false)
        if (positionMs >= from) {
            finishes.putIfAbsent(key, clock())
            return Said(watched = true, again = false)
        }
        val finished = finishes[key]
        if (finished != null && clock() - finished < SAME_PLAY_MS && positionMs >= share(durationMs, ENDING_SHARE)) {
            return Said(watched = true, again = true)
        }
        finishes.remove(key)
        return Said(watched = false, again = false)
    }

    /** [key] is no longer as it was when finished: downloaded again, say. */
    fun forget(key: Key) {
        finishes.remove(key)
    }

    companion object {
        /**
         * The place from which a [kind] of [durationMs] is watched: just before
         * its [credits], unless they begin too early to be right. `null` when
         * its length isn't known.
         */
        fun finishedFrom(kind: ItemKind?, durationMs: Long?, credits: Marker?): Long? {
            if (durationMs == null || durationMs <= 0) return null
            val usual = share(durationMs, if (kind == ItemKind.Movie) MOVIE_SHARE else PLAYED_SHARE)
            val ending = share(durationMs, ENDING_SHARE)
            if (credits == null || credits.startMs < ending || credits.startMs >= durationMs) return usual
            // When a scene follows them, no sooner than without them.
            val earliest = if (durationMs - credits.endMs <= CREDITS_TAIL_MS) ending else usual
            return maxOf(earliest, credits.startMs - CREDITS_LEAD_MS)
        }

        private fun share(durationMs: Long, of: Double): Long = kotlin.math.ceil(durationMs * of).toLong()

        /** The share of a movie past which it counts as watched, without credits that say better… */
        const val MOVIE_SHARE = 0.925

        /** …and of an episode. */
        const val PLAYED_SHARE = 0.9

        /** Its ending: credits count only from this share on, and played again it is still the same play… */
        const val ENDING_SHARE = 0.8

        /** …for this long after it was finished. */
        const val SAME_PLAY_MS = 60 * 60_000L

        /** With credits, it counts as watched this long before they begin. */
        const val CREDITS_LEAD_MS = 20_000L

        /** Credits that end this close to the end of their file have nothing after them. */
        const val CREDITS_TAIL_MS = 15_000L
    }
}
