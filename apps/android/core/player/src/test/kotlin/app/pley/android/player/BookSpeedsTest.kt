package app.pley.android.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The speeds a book plays at, and the ones the car's Speed button goes through. */
class BookSpeedsTest {
    @Test
    fun `the car's Speed goes from 1x to 1,25x to 1,5x, and back to 1x`() {
        assertEquals(1.25f, nextCarBookSpeed(1f))
        assertEquals(1.5f, nextCarBookSpeed(1.25f))
        assertEquals(1f, nextCarBookSpeed(1.5f))
    }

    @Test
    fun `a speed picked on the phone goes on to the next of the car's, else back to 1x`() {
        assertEquals(1f, nextCarBookSpeed(0.8f))
        assertEquals(1f, nextCarBookSpeed(1.8f))
        assertEquals(1f, nextCarBookSpeed(2f))
    }

    @Test
    fun `the phone and the TV offer each of the car's speeds`() {
        assertTrue(BOOK_SPEEDS.containsAll(CAR_BOOK_SPEEDS))
        assertEquals(1f, BOOK_SPEEDS.first())
    }

    @Test
    fun `each speed is written as it is, in the language shown`() {
        assertEquals("1.25×", PlaybackSpeeds.label(1.25f, java.util.Locale.ENGLISH))
        assertEquals("1,25×", PlaybackSpeeds.label(1.25f, java.util.Locale.FRENCH))
        assertEquals("1×", PlaybackSpeeds.label(1f, java.util.Locale.ENGLISH))
        assertEquals("0.8×", PlaybackSpeeds.label(0.8f, java.util.Locale.ENGLISH))
    }
}
