package app.pley.android.player.subtitles

import androidx.compose.runtime.mutableStateOf
import app.pley.android.data.Settings
import app.pley.android.data.SubtitleFont
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Style picks quicker than the settings answer, and the look they make. */
@RunWith(RobolectricTestRunner::class)
class StyleDraftTest {
    private val saved = mutableListOf<Int>()
    private val draft = StyleDraft(1, mutableStateOf({ it: Int -> saved += it }), same = { a, b -> a == b })

    @Test
    fun `picks build on the last pick, not on the settings' slower answer`() {
        draft.pick(2)
        draft.pick(3)
        draft.pick(4)
        assertEquals(listOf(2, 3, 4), saved)
        // The settings answer the first picks: the draft keeps the last.
        draft.saved(2)
        assertEquals(4, draft.value)
        draft.saved(3)
        draft.saved(4)
        assertEquals(4, draft.value)
    }

    @Test
    fun `a value changed elsewhere takes over`() {
        draft.pick(2)
        draft.saved(7)
        assertEquals(7, draft.value)
        // Nothing is waiting any more: the next answer is taken as it is.
        draft.saved(2)
        assertEquals(2, draft.value)
    }

    @Test
    fun `a look is its own once anything but the position differs from the default`() {
        assertFalse(CaptionLook(raise = 0.15f).chosen().custom)
        assertTrue(CaptionLook(brightness = 0.7f).chosen().custom)
        assertTrue(CaptionLook(font = SubtitleFont.Serif).chosen().custom)
        assertFalse(CaptionLook(brightness = 0.7f, custom = true).copy(brightness = 1f).chosen().custom)
    }

    @Test
    fun `brightness dims the text's white only`() {
        val dim = CaptionLook.of(Settings(subtitleBrightness = 0.55f))
        assertEquals(0xFF8C8C8C.toInt(), dim.textColor)
        assertTrue(dim.custom)
        assertEquals(0xFFFFFFFF.toInt(), CaptionLook.of(Settings()).textColor)
        // A stored value between the levels reads as the nearest.
        assertEquals(0.85f, CaptionLook.of(Settings(subtitleBrightness = 0.8f)).brightness)
    }
}
