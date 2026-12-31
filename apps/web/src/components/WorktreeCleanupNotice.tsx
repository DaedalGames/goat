import { useNavigate } from "~/npm-shims/tanstack-react-router.tsx";
import { GOAT2_ENVIRONMENT_ID } from "../environment.ts";
import { useWebT } from "../i18n/index.ts";
import { serverEnvironment } from "../state/server";
import { useAtomCommand } from "../state/use-atom-command";
import { Button } from "./ui/button";

export function WorktreeCleanupNotice({ previewId, title }: { previewId: string; title: string }) {
  const t = useWebT();
  const respond = useAtomCommand(serverEnvironment.respondWorktreeCleanupPreview);
  const navigate = useNavigate();
  const review = () => {
    if (document.visibilityState !== "visible" || !document.hasFocus()) return;
    void respond({ environmentId: GOAT2_ENVIRONMENT_ID, input: { previewId, response: "seen" } });
    void navigate({ to: "/settings/storage", search: { scopeMachine: "" }, hash: "storage-cleanup" });
  };
  return (
    <div className="goat2-inbox-detail-scroll">
      <div className="goat2-inbox-detail-inner">
        <section className="goat2-inbox-card">
          <h1 className="m-0 text-sm font-semibold">{title}</h1>
          <Button type="button" size="sm" className="self-start" onClick={review}>{t("dock.defer.review")}</Button>
        </section>
      </div>
    </div>
  );
}
