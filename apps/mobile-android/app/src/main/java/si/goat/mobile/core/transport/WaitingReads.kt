package si.goat.mobile.core.transport

import android.content.Context
import android.content.SharedPreferences
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONObject
import si.goat.mobile.core.ffi.DirectThreadReadsUniFfi
import si.goat.mobile.core.ffi.RustReadCommand
import si.goat.mobile.core.ffi.RustReadMark
import si.goat.mobile.core.ffi.RustReadOutcome
import si.goat.mobile.core.ffi.RustReadRoute
import si.goat.mobile.core.ffi.ThreadReadsFfi

/**
 * Reads of this phone that their computers have not confirmed, saved on the phone. The rules are in the shared core (thread_reads/queue.rs).
 * Nothing here has a timer.
 */
internal class WaitingReads(private val clockMs: () -> Long, private val rules: ThreadReadsFfi = DirectThreadReadsUniFfi) {
    private var core = rules.readQueue(null)
    private var saved: SharedPreferences? = null
    private val connections = ConcurrentHashMap<String, String>()
    /** Hosts whose status on this connection does not name reads of linked machines. */
    private val cannotForward = ConcurrentHashMap.newKeySet<String>()
    /** Linked machines with waiting reads that were offline when their host last spoke of them. */
    private val offline = HashSet<RustReadRoute>()

    /** How far each waiting read reaches, by scoped thread id. */
    @Volatile var sequences: Map<String, Long> = emptyMap()
        private set

    /** Threads show something else now. */
    @Volatile var onChanged: () -> Unit = {}

    /** Reads can go out that could not before. */
    @Volatile var onDue: () -> Unit = {}

    @Synchronized
    fun attach(context: Context) {
        val file = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)
        if (saved != null) return
        core = rules.readQueue(file.getString(KEY, null))
        saved = file
        sequences = core.waiting()
    }

    /** Gives back the threads that could not be kept. */
    fun note(marks: List<RustReadMark>): List<String> = change { core.note(marks) }

    /** The person marked these unread. */
    fun forget(scopedIds: List<String>) {
        if (scopedIds.any { it in sequences }) change { core.forget(scopedIds) }
    }

    fun canForward(environmentId: String): Boolean = environmentId !in cannotForward

    fun forgetHost(environmentId: String) {
        connections.remove(environmentId)
        cannotForward.remove(environmentId)
        change { core.forgetHost(environmentId) }
    }

    fun next(): List<RustReadCommand> = core.nextCommands()

    /** [marking] changes the cards while the reads still cover them, so no thread shows as unread in between. */
    fun finish(
        command: RustReadCommand, answer: String?, errorCode: String?, isOnline: (nodeId: String) -> Boolean = { true },
        marking: (read: List<RustReadMark>) -> Unit,
    ): RustReadOutcome {
        val outcome = core.finish(command.token, command.isBatch, answer, errorCode, clockMs())
        // Its return is news even when its host said that it is away before this read.
        val nodeId = if (answer == null) JSONObject(command.paramsJson).optJSONObject("machine")?.optString("nodeId") else null
        if (nodeId != null && !isOnline(nodeId)) synchronized(offline) { offline += RustReadRoute(command.hostId, nodeId) }
        marking(outcome.read)
        change(isShown = outcome.refused.isNotEmpty()) {}
        return outcome
    }

    fun hostGone(environmentId: String) {
        connections.remove(environmentId)
        core.hostGone(environmentId)
    }

    /** News of a host: it is ready, or a linked machine can be back. */
    fun onFrame(environmentId: String, socketId: String, type: String, root: JSONObject, isOnline: (nodeId: String) -> Boolean) {
        when (type) {
            // It can have been updated meanwhile. The status that follows says what it takes now.
            "phone_hello" -> if (root.isNull("machine") && connections[environmentId] != socketId) cannotForward.remove(environmentId)
            "host_status" -> if (root.isNull("machine")) {
                val forwardsReads = root.optBoolean("remoteMarkRead")
                if (forwardsReads) cannotForward.remove(environmentId) else cannotForward.add(environmentId)
                ready(environmentId, socketId, root.optBoolean("markReadMany"), forwardsReads)
            }
            // An old host may never send its status.
            "cards_caught_up" -> if (root.isNull("machine") && connections[environmentId] != socketId) ready(environmentId, socketId, false, false)
            "fleet", "fleet_summary", "fleet_delta", "card_changed", "cards_changed" -> if (hostSpoke(environmentId, isOnline)) onDue()
        }
    }

    /** For a read that is about to be sent, so nothing else is sent for it. */
    fun readyUnlessKnown(environmentId: String, socketId: String, takesBatches: Boolean) {
        if (connections[environmentId] != socketId) connect(environmentId, socketId, takesBatches, forwardsReads = true)
    }

    private fun ready(environmentId: String, socketId: String, takesBatches: Boolean, forwardsReads: Boolean) {
        connect(environmentId, socketId, takesBatches, forwardsReads)
        if (sequences.isNotEmpty()) onDue()
    }

    private fun connect(environmentId: String, socketId: String, takesBatches: Boolean, forwardsReads: Boolean) {
        connections[environmentId] = socketId
        core.hostReady(environmentId, socketId, takesBatches, forwardsReads)
    }

    private fun hostSpoke(environmentId: String, isOnline: (nodeId: String) -> Boolean): Boolean {
        if (sequences.isEmpty()) return false
        var isDue = false
        for (route in core.routes().filter { it.hostId == environmentId }) {
            val isAway = route.nodeId?.let { !isOnline(it) } == true
            val canGoOut = when {
                isAway -> { synchronized(offline) { offline += route }; false }
                synchronized(offline) { offline.remove(route) } -> core.machineBack(route)
                else -> core.machineHeard(route, clockMs())
            }
            isDue = isDue || canGoOut
        }
        return isDue
    }

    private fun <T> change(isShown: Boolean = true, body: () -> T): T {
        val before: Map<String, Long>
        val after: Map<String, Long>
        val result = synchronized(this) {
            before = sequences
            val routes = core.routes()
            body().also {
                after = core.waiting()
                sequences = after
                if (before != after || routes != core.routes()) saved?.edit()?.putString(KEY, core.save())?.apply()
            }
        }
        if (isShown && before != after) onChanged()
        return result
    }

    private companion object {
        const val FILE = "goat_waiting_reads"
        const val KEY = "reads"
    }
}
