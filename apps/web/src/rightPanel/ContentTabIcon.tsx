import { ArtifactsIcon } from "../artifacts/ArtifactIcons.tsx";
import { AppsMark } from "../goat-apps/AppsMark.tsx";
import { GalleryIcon } from "../media-gen/GalleryIcon.tsx";
import type { ContentSurface } from "../rightPanelContentTabs.ts";

export function ContentTabIcon({ kind }: { readonly kind: ContentSurface["kind"] }) {
  if (kind === "artifact") return <ArtifactsIcon size={12} />;
  return kind === "media" ? <GalleryIcon className="size-3 shrink-0" /> : <AppsMark size={12} />;
}
