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
import androidx.compose.ui.platform.AbstractComposeView
import java.util.function.Consumer

/** Compose 1.7 keeps the node it found at search time. It can be gone by the time a person starts a long screenshot. */
@RequiresApi(31)
internal class ScrollCaptureComposeView(
    context: Context,
    private val content: @Composable () -> Unit,
) : AbstractComposeView(context) {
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

        override fun onScrollCaptureStart(session: ScrollCaptureSession, signal: CancellationSignal, onReady: Runnable) {
            val view = found.containingView
            if (view.isShown && !signal.isCanceled) {
                view.onScrollCaptureSearch(Rect(found.localVisibleRect), Point(found.positionInWindow)) { current ->
                    if (current.scrollBounds == session.scrollBounds) active = current.callback
                }
            }
            active?.onScrollCaptureStart(session, signal, onReady) ?: onReady.run()
        }

        override fun onScrollCaptureImageRequest(
            session: ScrollCaptureSession,
            signal: CancellationSignal,
            captureArea: Rect,
            onComplete: Consumer<Rect>,
        ) {
            // Android expects an empty result and no buffer when the requested region no longer exists.
            active?.onScrollCaptureImageRequest(session, signal, captureArea, onComplete) ?: onComplete.accept(Rect())
        }

        override fun onScrollCaptureEnd(onReady: Runnable) {
            val capture = active
            active = null
            capture?.onScrollCaptureEnd(onReady) ?: onReady.run()
        }
    }
}
