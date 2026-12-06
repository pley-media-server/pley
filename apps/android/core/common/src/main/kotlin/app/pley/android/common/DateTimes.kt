package app.pley.android.common

import android.content.Context
import android.content.res.Configuration
import android.icu.text.DateFormat as IcuDateFormat
import android.icu.util.TimeZone as IcuTimeZone
import android.text.format.DateFormat
import androidx.core.content.edit
import app.pley.android.model.format.DateStyle
import app.pley.android.model.format.DateTimeWriter
import app.pley.android.model.format.Skeletons
import app.pley.android.model.format.TimeStyle
import app.pley.android.model.format.uses24Hours
import java.time.ZoneId
import java.time.ZoneOffset
import java.util.Date
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Settings' Date format and Time format, as this device keeps them. */
data class DateTimeFormats(val date: DateStyle = DateStyle.Auto, val time: TimeStyle = TimeStyle.Auto)

/** The device's region ([DateTimes.region]) and whether it tells the time in 24 hours ([DateTimes.device24]). */
data class DeviceClock(val region: String?, val hours24: Boolean)

/**
 * How this device writes dates and times (docs/ANDROID.md, "Language"):
 * Settings' Date format and Time format ([formats], kept on the device and
 * set here as the app reads them), the device's region, which orders
 * English's Automatic, and its 12- or 24-hour setting, Automatic's clock.
 * Screens write with [writer]; the designsystem's `dateTimes()` makes one
 * again as any of these change.
 *
 * The formats are kept beside the settings too, in a small file read with
 * the first window's startup read ([readKept]): a picked format is the
 * first frame's, before the settings' DataStore is read.
 */
object DateTimes {
    private const val PREFERENCES = "date_time"
    private const val DATE = "date"
    private const val TIME = "time"

    private val _formats = MutableStateFlow(DateTimeFormats())

    /** Whether the settings were heard ([set]): what was kept no longer counts. */
    private var heard = false

    /** The formats picked in Settings; Automatic until they are read, or picked. */
    val formats: StateFlow<DateTimeFormats> = _formats.asStateFlow()

    @Volatile
    private var app: Context? = null

    /** ICU's formats, made once for each skeleton and locale: the guide writes two times for each program. */
    private val icuFormats = ConcurrentHashMap<Pair<String, Locale>, IcuDateFormat>()

    /**
     * Android's ICU, which writes a skeleton as the language does ("5 déc.
     * 2026", "下午9:05"). The date and time given are written as they are:
     * read as UTC by a format in GMT, so a change of the device's time zone
     * can't shift them. An ICU format isn't safe on two threads at once, and
     * ViewModels write off the main thread.
     */
    private val icu = Skeletons { at, skeleton, locale ->
        val format = icuFormats.getOrPut(skeleton to locale) {
            IcuDateFormat.getInstanceForSkeleton(skeleton, locale).apply { timeZone = IcuTimeZone.GMT_ZONE }
        }
        val date = Date.from(at.toInstant(ZoneOffset.UTC))
        synchronized(format) { format.format(date) }
    }

    /** The application is made (its onCreate): what [writer] reads the device's settings from where nothing is drawn. */
    fun started(context: Context) {
        app = context.applicationContext
    }

    /**
     * The formats this device kept last, off the main thread as the first
     * window's startup read is made: unless the settings were heard first.
     */
    fun readKept(context: Context) {
        val kept = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)
            .let { DateTimeFormats(DateStyle.of(it.getString(DATE, null)), TimeStyle.of(it.getString(TIME, null))) }
        synchronized(this) { if (!heard) _formats.value = kept }
    }

    /** The formats read from, or picked in, Settings: what is drawn next writes with them, and the next start's first frame. */
    fun set(formats: DateTimeFormats) {
        synchronized(this) {
            heard = true
            _formats.value = formats
        }
        val preferences = app?.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE) ?: return
        if (preferences.getString(DATE, null) != formats.date.code || preferences.getString(TIME, null) != formats.time.code) {
            preferences.edit {
                putString(DATE, formats.date.code)
                putString(TIME, formats.time.code)
            }
        }
    }

    /**
     * The device's region: the country of its first language ("en-GB" →
     * GB), which Android's language settings set as the region; `null`
     * without one. Never the app's locale, which is the language shown.
     */
    fun region(context: Context): String? = AppLanguage.deviceLocales(context).firstOrNull()?.country?.takeIf { it.isNotEmpty() }

    /** Whether the device tells the time in 24 hours: Automatic's clock. */
    fun device24(context: Context): Boolean = DateFormat.is24HourFormat(context)

    /** The last configuration [clock] was read in, and what it read. */
    @Volatile
    private var clockIn: Pair<Configuration, DeviceClock>? = null

    /**
     * The device's region and clock, read once for each [configuration]
     * (its region can ask the system): every date drawn asks, a guide's
     * cells each time they are drawn.
     */
    fun clock(context: Context, configuration: Configuration): DeviceClock {
        clockIn?.let { (at, read) -> if (at == configuration) return read }
        return DeviceClock(region(context), device24(context)).also { clockIn = Configuration(configuration) to it }
    }

    /**
     * A writer for [locale] (the language shown) in [formats], with
     * [context]'s region and 12- or 24-hour setting, reading unix seconds
     * in [zone]. Before the app is made (unit tests), no region and a
     * 12-hour clock.
     */
    fun writer(
        locale: Locale = AppLanguage.locale,
        formats: DateTimeFormats = _formats.value,
        context: Context? = app,
        zone: ZoneId = ZoneId.systemDefault(),
    ): DateTimeWriter = writer(locale, formats, region = context?.let(::region), device24 = context?.let(::device24) ?: false, zone = zone)

    /**
     * A writer for [locale] in [formats], with the device's [region] and
     * 12- or 24-hour setting ([device24]) as already read: for what writes
     * many ([region] can ask the system).
     */
    fun writer(
        locale: Locale,
        formats: DateTimeFormats,
        region: String?,
        device24: Boolean,
        zone: ZoneId = ZoneId.systemDefault(),
    ): DateTimeWriter = DateTimeWriter(
        locale = locale,
        dateStyle = formats.date,
        hours24 = uses24Hours(device24, formats.time),
        region = region,
        zone = zone,
        skeletons = icu,
    )
}
