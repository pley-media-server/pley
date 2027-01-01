package app.pley.android.downloads

import app.pley.android.downloads.FinishedPlays.Said
import app.pley.android.model.ItemKind
import app.pley.android.model.Marker
import app.pley.android.model.MarkerKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The server's rules (catalog.rs, `a_video_is_finished_just_before_its_credits` and `going_back_a_little_after_the_end_is_the_same_play`). */
class FinishedPlaysTest {
    private val hour = 3_600_000L

    /** The second of an hour that finishes it, with credits from second [credits]. */
    private fun finishedAt(credits: Long? = null, kind: ItemKind = ItemKind.Movie, until: Long = 3590): Long =
        FinishedPlays.finishedFrom(kind, hour, credits?.let { Marker(1, MarkerKind.Credits, it * 1000, until * 1000) })!! / 1000

    @Test
    fun aDownloadIsWatchedJustBeforeItsCredits() {
        assertEquals("92.5 %", 3330, finishedAt())
        assertEquals("an episode at 90 %", 3240, finishedAt(kind = ItemKind.Episode))
        assertEquals("but its credits say better", 3480, finishedAt(credits = 3500, kind = ItemKind.Episode))
        assertEquals("20 s before them", 3480, finishedAt(credits = 3500))
        assertEquals("sooner than 92.5 %", 2980, finishedAt(credits = 3000))
        assertEquals("never before 80 %", 2880, finishedAt(credits = 2890))
        assertEquals("too early to be right", 3330, finishedAt(credits = 2879))
        assertEquals("a scene after them", 3330, finishedAt(credits = 3000, until = 3580))
        assertEquals("a scene after late ones", 3480, finishedAt(credits = 3500, until = 3580))
        assertEquals("another cut's", 3330, finishedAt(credits = 3600))
        assertNull("length unknown", FinishedPlays.finishedFrom(ItemKind.Movie, null, null))
    }

    @Test
    fun goingBackALittleAfterTheEndIsTheSamePlay() {
        var now = 0L
        val plays = FinishedPlays { now }
        val key = Key("https://pley.example.com", 1, 7)
        val place = Said(watched = false, again = false)
        fun at(second: Long, of: Key = key) = plays.report(of, ItemKind.Movie, second * 1000, hour, null)

        assertEquals(place, at(3300))
        assertEquals(Said(watched = true, again = false), at(3400))
        now += 10 * 60_000
        assertEquals("paused there a while", Said(watched = true, again = true), at(3300))
        assertEquals("the start of its ending", Said(watched = true, again = true), at(2880))
        assertEquals("another title's place", place, at(3300, key.copy(itemId = 8)))
        // Further back, it is played again.
        assertEquals(place, at(2879))
        assertEquals(place, at(3300))
        // Another day, a place near the end is one.
        assertEquals(Said(watched = true, again = false), at(3400))
        now += 24 * 60 * 60_000
        assertEquals(place, at(3300))
    }
}
