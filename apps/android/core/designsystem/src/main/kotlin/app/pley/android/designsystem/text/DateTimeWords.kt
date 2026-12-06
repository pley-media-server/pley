package app.pley.android.designsystem.text

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import app.pley.android.common.DateTimes
import app.pley.android.model.format.DateTimeWriter

/**
 * What the screen writes dates and times with: Settings' Date format and
 * Time format, in the locale shown ([shownLocale]), with the device's
 * region and 12- or 24-hour setting, read once for each configuration.
 * Made again when a format is picked, or the locale, region or clock
 * changes, so a pick shows at once; not for a change of anything else.
 */
@Composable
fun dateTimes(): DateTimeWriter {
    val clock = DateTimes.clock(LocalContext.current, LocalConfiguration.current)
    val locale = shownLocale()
    val formats by DateTimes.formats.collectAsState()
    return remember(locale, clock, formats) { DateTimes.writer(locale, formats, region = clock.region, device24 = clock.hours24) }
}
