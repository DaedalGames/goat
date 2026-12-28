package si.goat.mobile.core.transport

import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import si.goat.mobile.Beta26Computer
import si.goat.mobile.Beta26Computer.Companion.ENV
import si.goat.mobile.core.ffi.NativeChangeKind
import si.goat.mobile.core.ffi.NativeClientChange
import si.goat.mobile.core.ffi.RustReadMark
import si.goat.mobile.core.ffi.RustReadRoute
import si.goat.mobile.features.threads.ThreadListStatus
import si.goat.mobile.features.threads.launched.launchedThread
import si.goat.mobile.features.threads.list.buildMarkAllReadPlan
import si.goat.mobile.features.threads.list.placeInPriority

/** Mark all as read reaches the computer, and a thread that was read stays out of Priority. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MarkAllReadPriorityTest {
    @Test
    fun aReadMadeWhileTheComputerIsAwayIsSentWhenItIsBack() = runTest(UnconfinedTestDispatcher()) {
        val computer = Beta26Computer.start(this)
        val card = JSONObject().put("id", "a").put("title", "a").put("status", "idle").put("unread", true).put("appliedSeq", 7)
        val cards = JSONObject().put("type", "cards_changed").put("subId", "sub-cards").put("cards", JSONArray().put(card))
        computer.emit(cards)
        val socket = computer.bridge.openedManagedSockets.last { it.first == ENV }.second.socketId
        computer.bridge.emitChange(
            NativeClientChange(revision = 2L, kind = NativeChangeKind.SOCKET_STATE_CHANGED, environmentId = ENV, socketId = socket, attachmentEpoch = 1L, connected = false),
        )
        runCurrent()
        val read = async { computer.client.markThreadsRead(listOf("$ENV::a"), 1L) }
        computer.pump()
        read.await()
        assertEquals(0, computer.sent("mark_read").size)
        val dials = computer.bridge.openedManagedSockets.size
        // The app dials again by itself.
        advanceTimeBy(60_000L)
        runCurrent()
        assertTrue(computer.bridge.openedManagedSockets.size > dials)
        computer.connect(ENV, epoch = 2L)
        computer.hello()
        computer.hostStatus {}
        computer.emit(cards)
        computer.pump()
        assertEquals(listOf(7L), computer.sent("mark_read").map { it.getLong("seq") })
    }

    /** The app closes before the computer is back. */
    @Test
    fun aWaitingReadIsSentAfterARestart() {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        fun mark(id: String, seq: Long) = RustReadMark("$ENV::$id", RustReadRoute(ENV, null), null, id, seq)
        val before = WaitingReads({ 1L }).apply { attach(context) }
        assertEquals(emptyList<String>(), before.note(listOf(mark("a", 7L), mark("b", 9L))))
        before.note(listOf(mark("b", 4L)))
        assertEquals("nobody is connected", 0, before.next().size)
        val after = WaitingReads({ 2L }).apply { attach(context) }
        assertEquals(mapOf("$ENV::a" to 7L, "$ENV::b" to 9L), after.sequences)
        after.onFrame(ENV, "s", "host_status", JSONObject().put("type", "host_status").put("markReadMany", true)) { true }
        val command = after.next().single()
        assertEquals("mark_read_many", command.method)
        after.finish(command, """{"markReadMany":{"failed":[]}}""", null) { read ->
            assertEquals("the cards change while the reads still cover them", read.size, after.sequences.size)
        }
        assertEquals(emptyMap<String, Long>(), WaitingReads({ 3L }).apply { attach(context) }.sequences)
    }

    /** Web: resolveThreadPriorityRank (threadListPriority.ts) gives a failed thread a place only while it is unread. */
    @Test
    fun aFailedThreadThatWasReadHasNoPlaceInPriority() {
        val failed = launchedThread("a", status = ThreadListStatus.FAILED)
        assertEquals(emptyList<Any>(), placeInPriority(listOf(failed.thread), mapOf(failed.thread.id to failed.metadata!!), emptyMap()))
    }

    @Test
    fun markAllAsReadCoversEveryPriorityRow() {
        val threads = (1..25).map { launchedThread("t$it", unread = true, sequence = 7L) }
        val plan = buildMarkAllReadPlan(threads.map { it.thread }, emptyMap(), threads.associate { it.thread.id to it.metadata!! })
        assertEquals(25, plan.reads.threads.size)
    }
}
