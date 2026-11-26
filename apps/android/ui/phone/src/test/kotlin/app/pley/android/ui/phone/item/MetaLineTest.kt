package app.pley.android.ui.phone.item

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.pley.android.screens.item.MetaPart
import app.pley.android.ui.phone.theme.PhoneTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The metadata line under a title: it wraps whole parts, and a "·" sits only between two on a line. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w412dp-h915dp-xxhdpi")
class MetaLineTest {
    @get:Rule
    val compose = createComposeRule()

    private val parts = listOf(
        MetaPart.Text("2022"),
        MetaPart.Text("1h 36m"),
        MetaPart.ContentRating("PG"),
        MetaPart.Badges(listOf("1080p", "5.1"), spoilersHidden = true),
    )

    private fun show(width: Dp) {
        compose.setContent { PhoneTheme { Box(Modifier.width(width)) { MetaLine(parts) } } }
        compose.waitForIdle()
    }

    private fun top(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.top

    private fun dots() = compose.onAllNodesWithText("·").fetchSemanticsNodes().filter { it.layoutInfo.isPlaced }

    @Test
    fun aWideLineHasEveryPartAndADotBetweenEach() {
        show(600.dp)
        assertEquals(3, dots().size)
        assertEquals(top("PG"), top("Spoilers hidden"), 2f)
    }

    @Test
    fun badgesThatWrapTakeNoDotWithThem() {
        show(240.dp)
        assertTrue("the badges wrap", top("1080p") > top("PG") + 10f)
        // Two dots, both on the first line, each with a part after it there.
        val placed = dots()
        assertEquals(2, placed.size)
        val pg = compose.onNodeWithText("PG").fetchSemanticsNode().boundsInRoot
        assertTrue(placed.all { it.boundsInRoot.right < pg.left + 1f })
    }
}
