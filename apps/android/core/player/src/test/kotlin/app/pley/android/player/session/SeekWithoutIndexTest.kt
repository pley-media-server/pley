package app.pley.android.player.session

import app.pley.android.data.LocalFile
import app.pley.android.data.LocalMedia
import app.pley.android.fixtures.FixtureIds
import app.pley.android.model.ItemDetail
import app.pley.android.model.PlaybackMode
import app.pley.android.model.ProgressState
import app.pley.android.model.StreamKind
import app.pley.android.player.PlayRequest
import app.pley.android.player.PlayerPhase
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/**
 * Files without an index (Matroska without Cues), which Media3 can only play
 * from their start: a seek or a resume plays the server's stream of them.
 */
@RunWith(RobolectricTestRunner::class)
class SeekWithoutIndexTest {
    private var h = SessionHarness()

    @After
    fun close() = h.close()

    private val tracks = EngineTracks(
        video = listOf(EngineTrack("und", "video/avc", null, supported = true)),
        audio = listOf(EngineTrack("en", "audio/mp4a-latm", 2, supported = true)),
    )

    /** The movie as it is, its tracks known and playing. */
    private fun playing(startMs: Long? = 0, indexed: Boolean = false): SessionPlaybackController {
        h.engine.indexed = indexed
        val c = h.play(PlayRequest(MOVIE, startMs = startMs))
        assertFalse(h.engine.source!!.hls)
        shows()
        return c
    }

    /** A movie with two audio tracks and picture subtitles, on a TV that plays it as it is. */
    private fun movieWithTracks(): ItemDetail {
        h.close()
        h = SessionHarness(caps = TestCaps.hdrTv())
        h.engine.indexed = false
        return Catalogue.movieWithTracks(h.api)
    }

    /** What was loaded last shows. */
    private fun shows() {
        h.engine.tracks(tracks)
        h.engine.ready()
        h.settle()
    }

    private fun modes() = h.playbackRequests().map { it.mode }

    private fun reported() = h.progress(MOVIE).map { it.second.positionMs }

    private fun download() {
        val file = runBlocking { h.api.item(MOVIE) }.files.first().id
        h.local = object : LocalMedia {
            override fun file(fileId: Long) = LocalFile(DOWNLOAD).takeIf { fileId == file }
        }
    }

    @Test
    fun `a file without an index plays as it is until it is sought in`() {
        val c = playing()
        h.advance(20_000)
        assertEquals(listOf(PlaybackMode.Auto), modes())
        assertEquals(20_000L, c.state.value.positionMs)
        assertNull(c.state.value.note)
    }

    @Test
    fun `a seek goes to a stream of the file, which plays on until the stream is ready`() {
        val c = playing()
        h.advance(10_000)
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.settle()
        val asked = h.playbackRequests().last()
        assertEquals(PlaybackMode.Remux, asked.mode)
        assertEquals(TARGET, asked.startMs)
        assertEquals(true, asked.keepPrevious)
        assertEquals("the segment it starts at is asked for", TARGET, h.warmups.single().second)
        // The engine would go to the start: it isn't told to seek.
        assertEquals(emptyList<Long>(), h.engine.seeks)
        assertEquals(TARGET, c.state.value.positionMs)
        assertEquals(PlayerPhase.Buffering, c.state.value.phase)
        h.advance(1_000)
        assertEquals("the playhead stays where it goes", TARGET, c.state.value.positionMs)

        h.advance(2_000)
        assertTrue(h.engine.source!!.hls)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertTrue(h.engine.prepared.last().playWhenReady)
        shows()
        h.advance(5_000)
        assertEquals(TARGET + 5_000, c.state.value.positionMs)
        assertEquals(PlayerPhase.Playing, c.state.value.phase)
        assertEquals("The original file can't be skipped through.", c.state.value.note)
        assertEquals("the first session is let go", 1, h.deletes().size)
        // The stream is sought in as any other.
        c.seekTo(60_000)
        h.settle()
        assertEquals(listOf(60_000L), h.engine.seeks)
        assertEquals(2, modes().size)
    }

    @Test
    fun `a file with an index is sought in as it is`() {
        val c = playing(indexed = true)
        c.seekTo(TARGET)
        h.advance(1_000)
        assertEquals(listOf(TARGET), h.engine.seeks)
        assertEquals(listOf(PlaybackMode.Auto), modes())
    }

    @Test
    fun `a resume plays the stream from there, and never says it is at the start`() {
        val c = playing(startMs = TARGET)
        assertEquals(1, h.engine.halts)
        assertEquals(listOf(PlaybackMode.Auto, PlaybackMode.Remux), modes())
        assertEquals(TARGET, h.playbackRequests().last().startMs)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertTrue("still meant to play", h.engine.prepared.last().playWhenReady)
        shows()
        h.advance(12_000)
        assertEquals(TARGET + 12_000, c.state.value.positionMs)
        assertTrue("reports: ${reported()}", reported().all { it >= TARGET })
    }

    @Test
    fun `a resume that was paused stays paused`() {
        h.engine.indexed = false
        val c = h.play(PlayRequest(MOVIE, startMs = TARGET))
        c.pause()
        shows()
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertFalse(h.engine.prepared.last().playWhenReady)
        shows()
        assertEquals(PlayerPhase.Paused, c.state.value.phase)
    }

    @Test
    fun `seeks in a row land where the last one goes`() {
        val c = playing()
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        c.seekTo(TARGET + 30_000)
        h.advance(4_000)
        assertEquals(2, h.engine.prepared.size)
        assertEquals(TARGET + 30_000, h.engine.prepared.last().startMs)
    }

    @Test
    fun `a quality picked while a seek waits plays from where the seek goes`() {
        val c = playing()
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        c.selectQuality("4m")
        h.advance(4_000)
        assertEquals(PlaybackMode.Transcode, modes().last())
        assertEquals(TARGET, h.engine.prepared.last().startMs)
    }

    @Test
    fun `back to the start needs no stream, and takes the place of a seek that waits for one`() {
        val c = playing()
        h.advance(10_000)
        c.seekTo(0)
        h.settle()
        assertEquals(listOf(PlaybackMode.Auto), modes())
        h.advance(10_000)

        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        c.seekTo(0)
        h.advance(5_000)
        assertEquals("the file plays on", 1, h.engine.prepared.size)
        assertEquals(listOf(0L, 0L), h.engine.seeks)
        assertEquals(5_000L, c.state.value.positionMs)
    }

    @Test
    fun `the file ending while a seek back waits isn't the end`() {
        val c = playing()
        h.engine.durationMs = 9_600_000
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        h.engine.end()
        h.advance(3_000)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertFalse(c.state.value.phase == PlayerPhase.Ended)
        assertFalse(runBlocking { h.api.item(MOVIE) }.userState.watched)
    }

    @Test
    fun `where the server can't stream it, a seek is refused and the file plays on`() {
        val c = playing()
        h.advance(10_000)
        h.api.refusedWith = 503
        c.seekTo(TARGET)
        h.settle()
        assertEquals("This file can't be skipped through", c.state.value.notice)
        assertEquals(PlayerPhase.Playing, c.state.value.phase)
        assertEquals(10_000L, c.state.value.positionMs)
        h.advance(5_000)
        assertEquals(15_000L, c.state.value.positionMs)
        assertEquals(1, h.engine.prepared.size)
        // Asked again, the server may have a transcode free.
        h.api.refusedWith = null
        c.seekTo(TARGET)
        h.advance(1_000)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
    }

    @Test
    fun `with no transcode free, a resume plays the file from its start and says so`() = resumeRefused(503)

    /** The server can't stream a file whose length nothing says. */
    @Test
    fun `where the server can't stream it, a resume plays the file from its start and says so`() = resumeRefused(400)

    private fun resumeRefused(status: Int) {
        h.engine.indexed = false
        val c = h.play(PlayRequest(MOVIE, startMs = TARGET))
        h.api.streamsRefusedWith = status
        shows()
        shows()
        h.advance(5_000)
        assertFalse(c.state.value.phase is PlayerPhase.Error)
        assertEquals("the stream is asked for once", 3, h.api.count("startPlayback"))
        assertEquals(listOf(PlaybackMode.Auto, PlaybackMode.Auto), modes())
        assertEquals("This file can't be skipped through", c.state.value.notice)
        assertEquals(0L, h.engine.prepared.last().startMs)
        assertFalse(h.engine.source!!.hls)
        assertEquals(5_000L, c.state.value.positionMs)
    }

    @Test
    fun `a stream that can't be made again later keeps the place, and the film doesn't start over`() {
        val c = playing()
        c.seekTo(TARGET)
        h.advance(1_000)
        shows()
        h.advance(10_000)
        h.api.refusedWith = 500
        h.engine.fail(EngineError.Http(410, "playback session expired"))
        h.settle()
        assertTrue((c.state.value.phase as PlayerPhase.Error).canRetry)
        h.api.refusedWith = null
        c.retry()
        h.settle()
        assertTrue(h.engine.source!!.hls)
        assertTrue("from ${h.engine.prepared.last().startMs}", h.engine.prepared.last().startMs >= TARGET + 10_000)
    }

    @Test
    fun `a change refused in place of a waiting seek leaves the next seek free to ask`() {
        val c = playing()
        h.advance(10_000)
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        // Another speed than 1x, on sound that only the server can decode: asked for in the seek's place, and refused.
        h.api.streamsRefusedWith = 503
        h.engine.soundUndecodable = true
        c.setSpeed(1.25f)
        h.advance(1_000)
        assertEquals(1f, c.state.value.speed)
        assertEquals(PlayerPhase.Playing, c.state.value.phase)
        assertTrue("where the file is: ${c.state.value.positionMs}", c.state.value.positionMs < 20_000)

        h.api.streamsRefusedWith = null
        h.engine.soundUndecodable = false
        c.seekTo(TARGET)
        h.advance(4_000)
        assertTrue(h.engine.source!!.hls)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
    }

    @Test
    fun `an audio track picked while a seek waits is the stream's too`() {
        val movie = movieWithTracks()
        val audio = movie.files.first().streams.filter { it.kind == StreamKind.Audio }
        val c = h.play(PlayRequest(movie.id, startMs = 0))
        assertFalse(h.engine.source!!.hls)
        shows()
        h.advance(10_000)
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        c.selectAudio(audio[1].index.toLong())
        h.advance(1_000)
        assertFalse("the file plays on, with the other track", h.engine.source!!.hls)
        assertEquals(1 to audio[1].language, h.engine.audioChoices.last())
        h.advance(3_000)
        assertTrue(h.engine.source!!.hls)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertEquals(audio[1].index, h.playbackRequests().last().audioIndex)
        assertEquals("the stream made with the track before is let go", 2, h.deletes().size)
    }

    @Test
    fun `picture subtitles picked while a seek waits are burned into the stream`() {
        val movie = movieWithTracks()
        val picture = movie.files.first().streams.first { it.kind == StreamKind.Subtitle && it.textBased == false }
        val c = h.play(PlayRequest(movie.id, startMs = 0))
        assertFalse(h.engine.source!!.hls)
        shows()
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        c.selectSubtitle(picture.index.toLong())
        h.advance(4_000)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertEquals(picture.index, h.playbackRequests().last().subtitleIndex)
    }

    @Test
    fun `a track refused with the seek it waited for leaves the file playing`() {
        val movie = movieWithTracks()
        val audio = movie.files.first().streams.filter { it.kind == StreamKind.Audio }
        val c = h.play(PlayRequest(movie.id, startMs = 0))
        assertFalse(h.engine.source!!.hls)
        shows()
        h.advance(10_000)
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        h.api.streamsRefusedWith = 503
        c.selectAudio(audio[1].index.toLong())
        h.advance(1_000)
        assertEquals("This file can't be skipped through", c.state.value.notice)
        assertEquals(PlayerPhase.Playing, c.state.value.phase)
        assertEquals(1, h.engine.prepared.size)
        assertEquals(12_000L, c.state.value.positionMs)
    }

    @Test
    fun `paused, a seek that waits stays paused, and Play goes on from where it goes`() {
        val c = playing()
        h.advance(10_000)
        c.pause()
        h.warmupMs = 3_000
        c.seekTo(TARGET)
        h.advance(1_000)
        // Play/Pause goes by it: Buffering would make it pause again.
        assertEquals(PlayerPhase.Paused, c.state.value.phase)
        assertEquals(TARGET, c.state.value.positionMs)
        c.play()
        h.settle()
        assertEquals(PlayerPhase.Buffering, c.state.value.phase)
        h.advance(3_000)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertTrue(h.engine.prepared.last().playWhenReady)
    }

    @Test
    fun `credits the file reaches while a seek back waits don't bring up Up Next`() {
        h.engine.indexed = false
        // 20 s long, its credits at 16 s.
        val c = h.play(PlayRequest(FixtureIds.SHOW_S1E1, startMs = 0))
        shows()
        h.advance(15_000)
        assertFalse("the file as it is", h.engine.source!!.hls)
        h.warmupMs = 3_000
        c.seekTo(5_000)
        h.advance(2_000)
        assertNull(c.state.value.upNextCard)
        h.advance(2_000)
        assertEquals(5_000L, h.engine.prepared.last().startMs)
        assertNull(c.state.value.upNextCard)
    }

    @Test
    fun `a resume with the server out of reach keeps its place for Try again`() {
        h.engine.indexed = false
        val c = h.play(PlayRequest(MOVIE, startMs = TARGET))
        h.api.unreachable += "startPlayback"
        h.engine.tracks(tracks)
        h.settle()
        assertTrue((c.state.value.phase as PlayerPhase.Error).canRetry)
        h.api.unreachable -= "startPlayback"
        c.retry()
        h.settle()
        assertEquals(TARGET, h.engine.prepared.last().startMs)
        assertTrue(h.engine.source!!.hls)
    }

    @Test
    fun `a file the engine loaded again goes on from where it was, by a stream`() {
        val c = playing()
        h.advance(60_000)
        h.engine.reload()
        h.advance(1_000)
        assertEquals(PlaybackMode.Remux, modes().last())
        assertTrue(h.engine.prepared.last().startMs in 59_000L..61_000L)
        assertTrue(c.state.value.positionMs in 59_000L..61_000L)
        assertTrue("stopped at the start: ${h.progress(MOVIE)}", h.progress(MOVIE).last { it.second.state == ProgressState.Stopped }.second.positionMs >= 59_000L)
    }

    @Test
    fun `a media controller's way back to the start is left alone`() {
        val c = playing()
        h.advance(60_000)
        h.engine.seekTo(0)
        h.advance(5_000)
        assertEquals(listOf(PlaybackMode.Auto), modes())
        assertEquals(5_000L, c.state.value.positionMs)
    }

    @Test
    fun `a server that gives the file as it is again isn't asked for ever`() {
        h.api.alwaysAsItIs = true
        val c = playing(startMs = TARGET)
        shows()
        h.advance(5_000)
        assertEquals(2, h.playbackRequests().size)
        assertFalse(c.state.value.phase is PlayerPhase.Error)
        assertEquals(5_000L, c.state.value.positionMs)
        assertEquals("This file can't be skipped through", c.state.value.notice)
    }

    @Test
    fun `a download streams from the server to seek, and plays on as it is with the server away`() {
        download()
        h.engine.indexed = false
        val c = h.play(PlayRequest(MOVIE, startMs = 0))
        assertEquals(DOWNLOAD, h.engine.source!!.url)
        shows()
        h.advance(10_000)
        h.api.unreachable += "startPlayback"
        c.seekTo(TARGET)
        h.settle()
        assertEquals("This file can't be skipped through", c.state.value.notice)
        h.advance(5_000)
        assertEquals(DOWNLOAD, h.engine.source!!.url)
        assertEquals(15_000L, c.state.value.positionMs)

        h.api.unreachable -= "startPlayback"
        c.seekTo(TARGET)
        h.advance(1_000)
        assertTrue(h.engine.source!!.hls)
        assertEquals(TARGET, h.engine.prepared.last().startMs)
    }

    @Test
    fun `a download resumed with the server away plays from its start and says so`() {
        download()
        h.engine.indexed = false
        h.api.unreachable += "startPlayback"
        val c = h.play(PlayRequest(MOVIE, startMs = TARGET))
        shows()
        shows()
        h.advance(5_000)
        assertFalse(c.state.value.phase is PlayerPhase.Error)
        assertEquals(DOWNLOAD, h.engine.source!!.url)
        assertEquals(5_000L, c.state.value.positionMs)
        assertEquals("This file can't be skipped through", c.state.value.notice)
    }

    private companion object {
        /** A generated movie the FixtureServer plays as it is: 2 h 40 min of 1080p H.264. */
        const val MOVIE = 7L
        const val TARGET = 3_600_000L
        const val DOWNLOAD = "file:///downloads/movie.mkv"
    }
}
