package si.goat.mobile.core.rpc

import si.goat.mobile.core.ffi.DirectThreadReadsUniFfi
import si.goat.mobile.core.models.ThreadSummary
import si.goat.mobile.features.threads.ThreadListItemMetadata

/** A thread whose read still waits on this phone shows as read, unless its card goes further. */
internal class WaitingReadOverlay(
    private val latestSeqByThread: Map<String, Long>,
    /** How far each waiting read reaches, by scoped thread id. */
    private val readHere: () -> Map<String, Long>,
) {
    fun over(row: Pair<ThreadSummary, ThreadListItemMetadata?>): Pair<ThreadSummary, ThreadListItemMetadata?> =
        if (isRead(row.first.id, readHere())) row.first.copy(unreadCount = 0) to row.second?.let(::asRead) else row

    fun overCards(cards: List<ThreadSummary>): List<ThreadSummary> {
        val waiting = readHere()
        return if (waiting.isEmpty()) cards else cards.map { if (isRead(it.id, waiting)) it.copy(unreadCount = 0) else it }
    }

    fun overMetadata(metadata: Map<String, ThreadListItemMetadata>): Map<String, ThreadListItemMetadata> {
        val waiting = readHere()
        return if (waiting.isEmpty()) metadata
        else metadata.mapValuesTo(LinkedHashMap(metadata.size)) { (id, own) -> if (isRead(id, waiting)) asRead(own) else own }
    }

    private fun isRead(scopedId: String, waiting: Map<String, Long>): Boolean {
        val seq = waiting[scopedId] ?: return false
        return !DirectThreadReadsUniFfi.showsUnread(cardUnread = true, appliedSeq = latestSeqByThread[scopedId] ?: 0L, readHere = seq)
    }

    private fun asRead(metadata: ThreadListItemMetadata) = metadata.copy(hasUnseenCompletion = false, wokeAtEpochMs = null)
}
