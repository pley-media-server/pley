package app.pley.android.designsystem.image

import android.os.Build
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.BlurredEdgeTreatment
import androidx.compose.ui.draw.blur
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import app.pley.android.common.ImageUrls
import app.pley.android.designsystem.reducedMotion
import app.pley.android.designsystem.theme.LocalPleyPalette
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import coil3.BitmapImage
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.compose.LocalPlatformContext
import coil3.decode.DataSource
import coil3.memory.MemoryCache
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.size.Precision
import coil3.size.Scale
import kotlin.math.sqrt
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * A movie's or show's title drawn as a picture, a see-through PNG of any
 * shape from about 1:1 to 8:1: [url] is the server's, absolute and
 * unsized; [aspect] its width over its height, `null` until the server
 * has measured it.
 */
@Immutable
data class TitleLogo(val url: String, val aspect: Double?) {
    companion object {
        /**
         * [item]'s logo where its name is shown: a movie's or a show's own.
         * A season's and an episode's is its show's, so only where [show]
         * says the show's name is what is shown. `null` without one.
         */
        fun of(item: ItemSummary, origin: String, show: Boolean = false): TitleLogo? {
            val url = item.logoUrl?.takeIf { it.isNotEmpty() } ?: return null
            val names = when (item.kind) {
                ItemKind.Movie, ItemKind.Show -> true
                ItemKind.Season, ItemKind.Episode -> show
                else -> false
            }
            return if (names) TitleLogo(absolute(url, origin), item.logoAspect) else null
        }
    }
}

/**
 * How title logos are sized, asked for and shown: the same rules in every
 * Pley app, held to packages/tv/test/fixtures/title-logo.json. One formula
 * sizes them all in a box of the most they may take, so that a square
 * emblem and an 8:1 wordmark weigh about the same.
 */
object TitleLogos {
    /** The shape assumed while the server hasn't measured the logo. */
    const val ASSUMED_ASPECT = 3.0

    /** How long the slot stays empty before the plain title shows instead. */
    const val WAIT_MS = 400L

    /** How long a logo fades in on phones, and crosses over from the plain title everywhere. */
    const val FADE_MS = 200

    /** How long a logo fades in on TVs. */
    const val TV_FADE_MS = 150

    private const val NARROWEST = 0.8
    private const val WIDEST = 8.0

    /** Whether [aspect] is the server's measure; `null` or nothing is none yet. */
    fun measured(aspect: Double?): Boolean = aspect != null && aspect.isFinite() && aspect > 0.0

    /** [aspect] as the formula takes it: the assumed one without a measure, held between 0.8 and 8. */
    fun aspect(aspect: Double?): Double = (aspect?.takeIf { measured(it) } ?: ASSUMED_ASPECT).coerceIn(NARROWEST, WIDEST)

    /**
     * The logo's size in [box]: `w = min(maxW, maxH·a, √(½·maxW·maxH·a))`,
     * `h = w / a`, with `a` as [aspect] holds it.
     */
    fun size(aspect: Double?, box: DpSize): DpSize {
        val a = aspect(aspect)
        val maxW = box.width.value.toDouble()
        val maxH = box.height.value.toDouble()
        val w = minOf(maxW, maxH * a, sqrt(0.5 * maxW * maxH * a))
        return DpSize(w.toFloat().dp, (w / a).toFloat().dp)
    }

    /**
     * The width to ask the server for: the logo's own, or the box's while
     * its shape isn't measured, so a wide one isn't drawn larger than it came.
     */
    fun askWidth(aspect: Double?, box: DpSize): Dp = if (measured(aspect)) size(aspect, box).width else box.width

    /**
     * [url] for a screen of a [light] theme or a dark one: the server turns
     * a logo around that would vanish there (black on dark, white on light).
     */
    fun toned(url: String, light: Boolean): String {
        val fragment = url.indexOf('#').takeIf { it >= 0 }
        val base = if (fragment != null) url.substring(0, fragment) else url
        val tail = if (fragment != null) url.substring(fragment) else ""
        val kept = base.substringAfter('?', "").split('&').filter { it.isNotEmpty() && !it.startsWith("on=") }
        val params = kept + "on=${if (light) "light" else "dark"}"
        return base.substringBefore('?') + "?" + params.joinToString("&") + tail
    }

    /** [url] drawn [px] wide (the server's next width up) on a [light] screen or a dark one. */
    fun address(url: String, px: Int, light: Boolean): String = toned(ImageUrls.sized(url, px), light)

    /**
     * The request for [logo] in [box] on a [light] screen or a dark one, at
     * [density]. Asked for by its own address rather than as an
     * [ArtworkImage], so that it is found in the memory cache by it. A logo
     * is never made larger than the server sends it.
     */
    fun request(context: PlatformContext, logo: TitleLogo, box: DpSize, light: Boolean, density: Density): ImageRequest {
        val width = with(density) { askWidth(logo.aspect, box).roundToPx() }.coerceAtLeast(1)
        val height = with(density) { box.height.roundToPx() }.coerceAtLeast(1)
        return ImageRequest.Builder(context)
            .data(address(logo.url, width, light))
            .size(width, height)
            .scale(Scale.FIT)
            .precision(Precision.INEXACT)
            .build()
    }

    /** How a logo shows as it comes: fading in over [fadeMillis] (0: at once), and whether it crosses over [fromText]. */
    data class Arrival(val fadeMillis: Int, val fromText: Boolean)

    /**
     * How a logo shows: at once from the image [cached] or with [reduced]
     * motion; else faded in over [fadeMillis] in its empty slot, or, come
     * [late] (after [WAIT_MS], the title showing), crossed over from the
     * title in [FADE_MS]. A [fadeMillis] of 0 (the slowest TVs) never fades.
     */
    fun arrival(cached: Boolean, late: Boolean, reduced: Boolean, fadeMillis: Int): Arrival {
        val fade = when {
            reduced || cached || fadeMillis == 0 -> 0
            late -> FADE_MS
            else -> fadeMillis
        }
        return Arrival(fade, fromText = late && !cached)
    }

    /** Logos that didn't load or decode, by address, for the rest of the session: their titles show as text at once. */
    private val failed = object : LinkedHashMap<String, Unit>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Unit>?): Boolean = size > FAILED_KEPT
    }

    /** Whether the logo at [address] failed before. */
    fun hasFailed(address: String): Boolean = synchronized(failed) { address in failed }

    internal fun markFailed(address: String) = synchronized(failed) { failed[address] = Unit }

    private const val FAILED_KEPT = 256
}

/**
 * Where a title logo is in its coming ([rememberTitleLogo]): its slot
 * empty while it loads, the logo, or the plain title, which shows alone
 * when there is none or it failed, and in the kept slot when it takes
 * longer than [TitleLogos.WAIT_MS]. A logo that comes after that crosses
 * over from the title once.
 */
@Stable
class TitleLogoState internal constructor(private val logo: TitleLogo?, failedBefore: Boolean, internal val cached: Boolean) {
    internal var bitmap: ImageBitmap? by mutableStateOf<ImageBitmap?>(null)

    /** Whether the slot waited its time out, so the title shows until the logo comes. */
    internal var late: Boolean by mutableStateOf(false)

    /** Whether there is no logo to come: none, or it didn't load or decode. */
    internal var failed: Boolean by mutableStateOf(logo == null || failedBefore)

    /** Whether the title has made way for a logo that came late. */
    internal var textGone: Boolean by mutableStateOf(false)

    /** How much the logo shows, 0 to 1; the title shows under it the rest. */
    internal val opacity = Animatable(0f)

    /**
     * How tall the title is in [box], [text] being its plain title's
     * height, so that a layout counts what [TitleLogo] draws: the text
     * alone where there is no logo; the slot, or the text where it is
     * taller, while the text shows for a logo that is late; else the logo.
     */
    fun height(box: DpSize, text: Dp): Dp = when {
        failed -> text
        late && !textGone -> maxOf(text, size(box).height)
        else -> size(box).height
    }

    /**
     * The logo's width over its height: the server's, else the picture's
     * own once it is in, else none yet ([TitleLogos.ASSUMED_ASPECT]).
     */
    val aspect: Double?
        get() = logo?.aspect?.takeIf { TitleLogos.measured(it) }
            ?: bitmap?.let { if (it.height > 0) it.width.toDouble() / it.height else null }

    /** The logo's size in [box] ([TitleLogos.size]). */
    fun size(box: DpSize): DpSize = TitleLogos.size(aspect, box)
}

/**
 * Loads [logo] for a slot in [box] and says how it is coming
 * ([TitleLogoState]); [TitleLogo] draws it. In the memory cache it shows
 * at once; otherwise its slot waits up to [TitleLogos.WAIT_MS] and the
 * logo fades in over [fadeMillis], or the title shows and the logo
 * crosses over from it when it comes ([TitleLogos.arrival]). Nothing fades
 * with reduced motion. The screen's theme says which tone it is drawn on
 * ([TitleLogos.toned]).
 */
@Composable
fun rememberTitleLogo(logo: TitleLogo?, box: DpSize, fadeMillis: Int = TitleLogos.FADE_MS): TitleLogoState {
    val light = LocalPleyPalette.current.light
    val context = LocalPlatformContext.current
    val loader = LocalArtworkImageLoader.current ?: SingletonImageLoader.get(context)
    val density = LocalDensity.current
    val request = remember(logo, box, light, density, context) { logo?.let { TitleLogos.request(context, it, box, light, density) } }
    val state = remember(request, loader) {
        val address = request?.data as? String
        TitleLogoState(
            logo,
            failedBefore = address != null && TitleLogos.hasFailed(address),
            cached = address != null && loader.memoryCache?.get(MemoryCache.Key(address)) != null,
        )
    }
    val reduced = reducedMotion()
    if (request != null && !state.failed) {
        LaunchedEffect(state) {
            coroutineScope {
                // In the memory cache it comes straight back: no wait for it.
                val wait = if (state.cached) {
                    null
                } else {
                    launch {
                        delay(TitleLogos.WAIT_MS)
                        state.late = true
                    }
                }
                val result = loader.execute(request)
                wait?.cancel()
                val bitmap = ((result as? SuccessResult)?.image as? BitmapImage)?.bitmap
                if (result !is SuccessResult || bitmap == null) {
                    (request.data as? String)?.let(TitleLogos::markFailed)
                    state.failed = true
                    return@coroutineScope
                }
                state.bitmap = bitmap.asImageBitmap()
                val cached = state.cached || result.dataSource == DataSource.MEMORY_CACHE
                val arrival = TitleLogos.arrival(cached, state.late, reduced, fadeMillis)
                if (arrival.fadeMillis == 0) {
                    state.opacity.snapTo(1f)
                } else {
                    state.opacity.animateTo(1f, tween(arrival.fadeMillis, easing = LinearEasing))
                }
                state.textGone = true
            }
        }
    }
    return state
}

/**
 * Loads a logo ahead of its showing, as [rememberTitleLogo] asks for it
 * in a slot in [box], so that it is in the cache when it shows: the next
 * title a hero turns to.
 */
@Composable
fun rememberTitleLogoPrefetch(box: DpSize): (TitleLogo?) -> Unit {
    val light = LocalPleyPalette.current.light
    val context = LocalPlatformContext.current
    val loader = LocalArtworkImageLoader.current ?: SingletonImageLoader.get(context)
    val density = LocalDensity.current
    return remember(light, context, loader, density, box) {
        { logo: TitleLogo? ->
            val request = logo?.let { TitleLogos.request(context, it, box, light, density) }
            val address = request?.data as? String
            if (request != null && address != null && !TitleLogos.hasFailed(address)) loader.enqueue(request)
        }
    }
}

/**
 * The title as its logo, [state]'s ([rememberTitleLogo]), in [box], or
 * as [text] where there is none or it failed. While the logo is late,
 * [text] shows at the foot of its slot, which stays (as tall as the slot
 * at the least), and the logo crosses over from it. The logo sits
 * at [alignment], where the title's last line sat; [shadow] is the one
 * the title has on that screen, if any (blurred from Android 12; none
 * before). Screen readers hear [title] as a heading where the logo is.
 */
@Composable
fun TitleLogo(
    state: TitleLogoState,
    title: String,
    box: DpSize,
    modifier: Modifier = Modifier,
    alignment: Alignment = Alignment.BottomStart,
    shadow: Shadow? = null,
    text: @Composable () -> Unit,
) {
    if (state.failed) {
        Box(modifier, contentAlignment = alignment) { text() }
        return
    }
    val bitmap = state.bitmap
    // The slot is kept while the logo is on its way, the late title at its foot, so nothing moves when either shows.
    Box(modifier, contentAlignment = alignment) {
        if (state.late && !state.textGone) {
            Box(Modifier.graphicsLayer { alpha = 1f - state.opacity.value }) { text() }
        }
        // Screen readers hear the title from the text while it is all there is, not from an empty slot as well.
        val named = !state.late || bitmap != null
        Box(Modifier.size(state.size(box)).then(if (named) Modifier.semantics { heading(); contentDescription = title } else Modifier)) {
            if (bitmap != null) {
                if (shadow != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    val blur = with(LocalDensity.current) { shadow.blurRadius.toDp() }
                    Image(
                        bitmap,
                        contentDescription = null,
                        modifier = Modifier
                            .matchParentSize()
                            .graphicsLayer {
                                alpha = state.opacity.value
                                translationX = shadow.offset.x
                                translationY = shadow.offset.y
                            }
                            .blur(blur, BlurredEdgeTreatment.Unbounded),
                        alignment = alignment,
                        contentScale = ContentScale.Fit,
                        colorFilter = ColorFilter.tint(shadow.color),
                    )
                }
                Image(
                    bitmap,
                    contentDescription = null,
                    modifier = Modifier.matchParentSize().graphicsLayer { alpha = state.opacity.value },
                    alignment = alignment,
                    contentScale = ContentScale.Fit,
                )
            }
        }
    }
}
