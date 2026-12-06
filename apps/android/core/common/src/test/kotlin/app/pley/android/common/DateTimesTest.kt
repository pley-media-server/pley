package app.pley.android.common

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import app.pley.android.model.format.DateForm
import app.pley.android.model.format.DateStyle
import app.pley.android.model.format.TimeStyle
import java.time.LocalDate
import java.time.LocalTime
import java.util.Locale
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What DateTimes keeps and reads: ICU's formats made once, the region and clock once per configuration, the formats for the next start. */
@RunWith(RobolectricTestRunner::class)
class DateTimesTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val day = LocalDate.of(2026, 12, 5)

    @Test
    fun icuWritesTheSameEachTimeWhateverTheTimeZone() {
        val french = DateTimes.writer(Locale.FRENCH, DateTimeFormats(), region = null, device24 = false)
        val first = french.date(day, DateForm.Full)
        assertEquals("5 déc. 2026", first)
        val zone = TimeZone.getDefault()
        try {
            // A day ahead of UTC: a format reading the device's zone would write another day.
            TimeZone.setDefault(TimeZone.getTimeZone("Pacific/Kiritimati"))
            assertEquals(first, french.date(day, DateForm.Full))
        } finally {
            TimeZone.setDefault(zone)
        }
        val chinese = DateTimes.writer(Locale.SIMPLIFIED_CHINESE, DateTimeFormats(), region = null, device24 = false)
        val time = chinese.time(LocalTime.of(21, 5))
        assertTrue(time, "9:05" in time)
        assertEquals(time, chinese.time(LocalTime.of(21, 5)))
    }

    @Test
    fun theRegionAndClockAreReadOnceForEachConfiguration() {
        val configuration = context.resources.configuration
        assertSame(DateTimes.clock(context, configuration), DateTimes.clock(context, configuration))
    }

    @Test
    fun theFormatsPickedAreKeptForTheNextStart() {
        DateTimes.started(context)
        val picked = DateTimeFormats(DateStyle.DmyDots, TimeStyle.Hours24)
        try {
            DateTimes.set(picked)
            // Heard from the settings: what was kept before no longer counts.
            DateTimes.readKept(context)
            assertEquals(picked, DateTimes.formats.value)
            val kept = context.getSharedPreferences("date_time", Context.MODE_PRIVATE)
            assertEquals("dmy-dots", kept.getString("date", null))
            assertEquals("24", kept.getString("time", null))
        } finally {
            DateTimes.set(DateTimeFormats())
        }
    }
}
