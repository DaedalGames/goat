package si.goat.mobile.app

import android.content.Context
import android.graphics.Point
import android.graphics.Rect
import android.os.CancellationSignal
import android.view.ScrollCaptureCallback
import android.view.ScrollCaptureSession
import android.view.ScrollCaptureTarget
import androidx.annotation.RequiresApi
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.AbstractComposeView
import java.util.function.Consumer

/** Compose 1.7 keeps the node it found at search time. It can be gone by the time a person starts a long screenshot. */
@RequiresApi(31)
internal class ScrollCaptureComposeView(
    context: Context,
    content: @Composable () -> Unit,
) : AbstractComposeView(context) {
    var content by mutableStateOf(content)
    @Composable override fun Content() = content()

    override fun dispatchScrollCaptureSearch(localVisibleRect: Rect, windowOffset: Point, targets: Consumer<ScrollCaptureTarget>) {
        super.dispatchScrollCaptureSearch(localVisibleRect, windowOffset) { found ->
            val view = found.containingView
            // Leave embedded Android views and their callbacks alone.
            if (view.parent !== this || found.scrollBounds == null) targets.accept(found)
            else targets.accept(ScrollCaptureTarget(view, found.localVisibleRect, found.positionInWindow, SessionTarget(found)).apply {
                scrollBounds = found.scrollBounds
            })
        }
    }

    private class SessionTarget(private val found: ScrollCaptureTarget) : ScrollCaptureCallback by found.callback {
        private var active: ScrollCaptureCallback? = null

        private fun currentTarget(session: ScrollCaptureSession): ScrollCaptureCallback? {
            val view = found.containingView
            if (!view.isShown) return null
            var result: ScrollCaptureCallback? = null
            view.onScrollCaptureSearch(Rect(found.localVisibleRect), Point(found.positionInWindow)) { current ->
                if (current.scrollBounds == session.scrollBounds) result = current.callback
            }
            return result
        }

        override fun onScrollCaptureStart(session: ScrollCaptureSession, signal: CancellationSignal, onReady: Runnable) {
            active = if (signal.isCanceled) null else currentTarget(session)
            active?.onScrollCaptureStart(session, signal, onReady) ?: onReady.run()
        }

        override fun onScrollCaptureImageRequest(
            session: ScrollCaptureSession,
            signal: CancellationSignal,
            captureArea: Rect,
            onComplete: Consumer<Rect>,
        ) {
            // A request may have been resolved elsewhere since the last tile. Release Compose's session
            // and report an empty area without sending a buffer if its scroll container disappeared.
            val capture = active ?: return onComplete.accept(Rect())
            if (currentTarget(session) == null) return onScrollCaptureEnd { onComplete.accept(Rect()) }
            capture.onScrollCaptureImageRequest(session, signal, captureArea, onComplete)
        }

        override fun onScrollCaptureEnd(onReady: Runnable) {
            val capture = active
            active = null
            capture?.onScrollCaptureEnd(onReady) ?: onReady.run()
        }
    }
}
