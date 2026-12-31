// Official 1st-party GOAT Apps Marketplace Catalog (M0 Contracts).
import { DEFAULT_GOAT_APP_PERMISSIONS, type CatalogEntry } from "./types.ts";

export const OFFICIAL_APPS_CATALOG = Object.freeze([
  {
    id: "goat-canvas",
    rank: 1,
    badge: "official",
    category: "design",
    repoUrl: "https://github.com/goat-si/goat-canvas",
    pinnedSha: "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
    manifest: {
      schemaVersion: 1,
      id: "goat-canvas",
      slug: "goat_canvas",
      name: "GOAT Canvas",
      description:
        "Clean-room MIT HTML/CSS visual UI design canvas with live KV sync, composer selection chips, and Everywhere ACP/MCP tools.",
      version: "0.1.0",
      level: 1,
      runtime: {
        entry: "dist/index.html",
        bundleMaxBytes: 33_554_432,
        wasm: false,
      },
      ui: {
        slots: ["rail", "right_dock", "tab"],
        defaultSlot: "right_dock",
        icon: "canvas",
      },
      permissions: { ...DEFAULT_GOAT_APP_PERMISSIONS },
      mcp: {
        namespace: "app.goat_canvas",
        tools: [
          { name: "list_frames", description: "List artboard frames on the current or specified page." },
          { name: "read_layers", description: "Read the layer tree or sanitized HTML of a frame or layer." },
          { name: "find_layers", description: "Search layers by text, tag, or name across frames." },
          { name: "patch_layers", description: "Atomically apply immutable layer patch operations with optimistic expectedRev check." },
          { name: "read_selection", description: "Read the currently selected frame/layer IDs." },
          { name: "screenshot", description: "Render a PNG data URL snapshot of a frame or layer." },
          { name: "read_code", description: "Export clean React+Tailwind or inline-CSS HTML." },
          { name: "comments", description: "List, add, reply to, or resolve canvas comment pins." },
        ],
      },
    },
  },
  {
    id: "goat-hwp",
    rank: 2,
    badge: "wasm",
    category: "documents",
    repoUrl: "https://github.com/goat-si/goat-hwp",
    pinnedSha: "b2c3d4e5f60718293a4b5c6d7e8f901234567890",
    manifest: {
      schemaVersion: 1,
      id: "goat-hwp",
      slug: "goat_hwp",
      name: "GOAT HWP",
      description:
        "Rust-Wasm HWP & HWPX reader and structured table editor running completely offline inside the Level 1 sandbox.",
      version: "0.1.0",
      level: 1,
      runtime: {
        entry: "dist/index.html",
        bundleMaxBytes: 33_554_432,
        wasm: true,
      },
      ui: {
        slots: ["right_dock", "tab"],
        defaultSlot: "tab",
        icon: "hwp",
      },
      permissions: { ...DEFAULT_GOAT_APP_PERMISSIONS },
      mcp: {
        namespace: "app.goat_hwp",
        tools: [
          { name: "read_sections", description: "Extract sections, paragraphs, and tables from an HWP/HWPX document." },
          { name: "patch_paragraph", description: "Update a paragraph or table cell with optimistic expectedRev check." },
          { name: "export_hwpx", description: "Serialize the edited document back into an HWPX package." },
        ],
      },
    },
  },
  {
    id: "goat-slides",
    rank: 3,
    badge: "official",
    category: "presentations",
    repoUrl: "https://github.com/goat-si/goat-slides",
    pinnedSha: "c3d4e5f60718293a4b5c6d7e8f901234567890ab",
    manifest: {
      schemaVersion: 1,
      id: "goat-slides",
      slug: "goat_slides",
      name: "GOAT Slides",
      description:
        "PPTX slide deck studio with structured slide tree inspection, composer slide-chip targeting, and clean deck export.",
      version: "0.1.0",
      level: 1,
      runtime: {
        entry: "dist/index.html",
        bundleMaxBytes: 33_554_432,
        wasm: false,
      },
      ui: {
        slots: ["right_dock", "tab"],
        defaultSlot: "right_dock",
        icon: "slides",
      },
      permissions: { ...DEFAULT_GOAT_APP_PERMISSIONS },
      mcp: {
        namespace: "app.goat_slides",
        tools: [
          { name: "list_slides", description: "List slides with titles and speaker notes." },
          { name: "patch_slide", description: "Atomically patch slide text boxes, layout, or speaker notes." },
          { name: "export_pptx", description: "Generate a PPTX archive from the current deck." },
        ],
      },
    },
  },
  {
    id: "openpeach",
    rank: 4,
    badge: "sidecar",
    category: "sidecar",
    repoUrl: "https://github.com/goat-si/openpeach-app",
    pinnedSha: "d4e5f60718293a4b5c6d7e8f901234567890abcd",
    manifest: {
      schemaVersion: 1,
      id: "openpeach",
      slug: "openpeach",
      name: "OpenPeach",
      description:
        "Level 2 local lazy_stdio MCP sidecar wrapper for local creative asset automation with automatic idle reaping.",
      version: "0.1.0",
      level: 2,
      runtime: {
        entry: "dist/index.html",
        sidecar: {
          command: "openpeach-mcp",
          args: ["--stdio", "--sandbox-cwd"],
          idleTimeoutSecs: 300,
        },
      },
      ui: {
        slots: ["right_dock", "tab"],
        defaultSlot: "right_dock",
        icon: "sidecar",
      },
      permissions: { ...DEFAULT_GOAT_APP_PERMISSIONS },
      mcp: {
        namespace: "app.openpeach",
        tools: [
          { name: "inspect_workspace", description: "Inspect local workspace assets managed by OpenPeach." },
          { name: "render_asset", description: "Render a local asset pipeline step through the idle-reaped stdio sidecar." },
        ],
      },
    },
  },
  {
    id: "speedwagon-fedi", rank: 5, category: "bridge", badge: "official",
    manifest: { id: "speedwagon-fedi", name: "Speedwagon Fedi", description: "Remote MCP, signed webhooks" },
  },
] as const satisfies readonly CatalogEntry[]);

export function filterCatalogApps(
  entries: readonly CatalogEntry[],
  query: string,
  category: "all" | CatalogEntry["category"],
): CatalogEntry[] {
  const needle = query.trim().toLowerCase();
  return entries.filter((entry) => {
    if (category !== "all" && entry.category !== category) return false;
    if (!needle) return true;
    return (
      entry.manifest.name.toLowerCase().includes(needle) ||
      entry.manifest.id.toLowerCase().includes(needle) ||
      entry.manifest.description.toLowerCase().includes(needle) ||
      (entry.category !== "bridge" && entry.manifest.mcp.namespace.toLowerCase().includes(needle))
    );
  });
}
