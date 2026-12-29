package si.goat.mobile.ui.features.threads

import org.junit.Assert.assertNull
import org.junit.Test
import si.goat.mobile.features.threads.ThreadListItemMetadata
import si.goat.mobile.core.models.ThreadSummary
import si.goat.mobile.features.threads.list.resolveThreadPrControl

class ThreadsListV2PartitionTest {
    private val item = ThreadSummary(
        id = "t1", title = "Thread t1", projectName = "Display name", environmentName = "Mac Studio",
        updatedRelativeLabel = "5m", environmentId = "host-1", pullRequestNumber = 42,
    )

    @Test
    fun singlePullRequestRequiresRealProjectAndRepositoryIdentifiers() {
        assertNull(resolveThreadPrControl(item, null))
        assertNull(resolveThreadPrControl(item, ThreadListItemMetadata("t1", "host-1", projectId = "project")))
        assertNull(resolveThreadPrControl(item, ThreadListItemMetadata("t1", "host-1", prRepository = "owner/repo")))
    }
}
