# Worktree cleanup previews in Inbox

Base `fdf5020d277546f37dc11bd88f3a2c9fbf56e843` on `goat2_cleanup-inbox`. Independent of the update control.

At GOAT 1 `916b5ccc1b2`, `apps/web/src/components/WorktreeCleanupNotice.tsx:49-66` marked a preview seen while posting a toast. The GOAT 2 host at `crates/goat2-host-worktree/src/worktree/cleanup_preview.rs:205-247` distinguishes the 72-hour unseen window from the 24-hour window after acknowledgement. Keep those rules unchanged.

The Inbox summary, list and detail share the local preview with the existing connection and permission gates. An explicit press on the warning in a visible, focused document submits the displayed preview id. The local feed also checks for replacement before dispatch. Plan review identified that the earlier Settings scope could point to a remote machine, so the link clears that scope. Existing requests keep their place ahead of the new notice.

NOT RUN: verification and captures pending the shared machine slot.
