#[cfg(unix)]
mod unix_tests {
    use std::path::Path;
    use std::sync::Arc;

    use goat2_contracts::{
        EngineConfig, EngineDriver, EngineRef, FollowUpMode, ThreadCreated, ThreadId, ThreadKind,
    };

    use super::super::super::{AssetError, AssetService, MAX_WORKSPACE_FILE};
    use crate::files::file_io::FileFailure;
    use crate::store::{LaneAStore, ThreadStore};

    const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89";
    const VALID_SVG: &[u8] =
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"></svg>";

    fn make_service(base: &Path) -> (Arc<LaneAStore>, AssetService, ThreadId) {
        let internal = base.join("goat2-data");
        std::fs::create_dir_all(&internal).unwrap();
        let (store, _) = LaneAStore::open(&internal).unwrap();
        let store = Arc::new(store);
        let tid = ThreadId::new("thr-host-media");
        let engine: EngineConfig = serde_json::from_value(serde_json::json!({
            "providerInstanceId": "antigravity-test",
            "modelSelection": {"instanceId": "antigravity-test", "model": "test"},
            "runtimeMode": "full-access",
            "cwd": base.join("repo").to_str().unwrap()
        }))
        .unwrap();
        store
            .create(
                &tid,
                ThreadCreated {
                    capability_ceiling: None,
                    kind: ThreadKind::User,
                    title: "test".into(),
                    project_id: None,
                    bot_id: None,
                    parent: None,
                    launched_by: None,
                    side_chat_of: None,
                    forked_from: None,
                    engine_ref: Some(EngineRef {
                        driver: EngineDriver::Antigravity,
                        id: "01234567-89ab-cdef-0123-456789abcdef".into(),
                    }),
                    workspace: None,
                    client_request_id: None,
                    request_hash: None,
                    engine,
                    follow_up_mode: FollowUpMode::Steer,
                    bot_work_kind: None,
                    google_workspace_connectors: None,
                },
            )
            .unwrap();
        let assets = AssetService::new(internal.join("threads"), store.clone(), Some(internal));
        (store, assets, tid)
    }

    #[test]
    fn host_media_serves_dot_folders_external_workspaces_svg_pdf_and_unicode_screenshots() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let repo = base.join("repo");
        let gestalt = base.join(".gestalt");
        let iosforge = base.join("iosforge");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&gestalt).unwrap();
        std::fs::create_dir_all(&iosforge).unwrap();

        let gestalt_png = gestalt.join("diagram.png");
        let iosforge_png = iosforge.join("stitched-sheet.png");
        let diagram_svg = gestalt.join("arch.svg");
        let spec_pdf = iosforge.join("spec.pdf");
        let mac_shot = iosforge.join("Screenshot 2026-12-11 at 12.00.00\u{202F}AM.png");
        std::fs::write(&gestalt_png, VALID_PNG).unwrap();
        std::fs::write(&iosforge_png, VALID_PNG).unwrap();
        std::fs::write(&diagram_svg, VALID_SVG).unwrap();
        std::fs::write(&spec_pdf, b"%PDF-1.7\n%ok\n").unwrap();
        std::fs::write(&mac_shot, VALID_PNG).unwrap();

        // Workspace-relative symlink into external `.gestalt` folder.
        std::os::unix::fs::symlink(&gestalt, repo.join(".gestalt")).unwrap();

        let (_store, assets, tid) = make_service(&base);
        let cwd = repo.to_str().unwrap();

        for (req, expected_ct) in [
            (gestalt_png.to_str().unwrap(), "image/png"),
            (iosforge_png.to_str().unwrap(), "image/png"),
            (diagram_svg.to_str().unwrap(), "image/svg+xml"),
            (spec_pdf.to_str().unwrap(), "application/pdf"),
            (".gestalt/diagram.png", "image/png"),
            // ASCII space query resolves macOS U+202F screenshot filename automatically.
            (
                iosforge
                    .join("Screenshot 2026-12-11 at 12.00.00 AM.png")
                    .to_str()
                    .unwrap(),
                "image/png",
            ),
        ] {
            let url = assets
                .mint_workspace_asset(cwd, req, Some(&tid))
                .unwrap_or_else(|e| panic!("failed to mint {req}: {e:?}"));
            let token = url.relative_url.split('/').nth(3).unwrap();
            let served = assets.serve(token).unwrap();
            assert_eq!(served.content_type, expected_ct, "{req}");
        }

        // Revision-keyed token reuse: second mint of unchanged file reuses the same token;
        // modifying the file mints a new token!
        let u1 = assets
            .mint_workspace_asset(cwd, iosforge_png.to_str().unwrap(), Some(&tid))
            .unwrap();
        let u2 = assets
            .mint_workspace_asset(cwd, iosforge_png.to_str().unwrap(), Some(&tid))
            .unwrap();
        assert_eq!(u1.relative_url, u2.relative_url);

        let mut updated_png = VALID_PNG.to_vec();
        updated_png.extend_from_slice(b"extra");
        std::fs::write(&iosforge_png, &updated_png).unwrap();
        let u3 = assets
            .mint_workspace_asset(cwd, iosforge_png.to_str().unwrap(), Some(&tid))
            .unwrap();
        assert_ne!(u1.relative_url, u3.relative_url);
    }

    #[test]
    fn host_media_blocks_secrets_fake_media_and_toctou_inode_swaps() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let repo = base.join("repo");
        let ssh_dir = base.join(".ssh");
        let external = base.join("external");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::create_dir_all(&external).unwrap();

        // Even if a secret file has PNG magic bytes, SensitivePathPolicy MUST block it.
        let ssh_key = ssh_dir.join("id_ed25519.png");
        let env_file = external.join(".env.png");
        let fake_png = external.join("fake.png");
        let html_file = external.join("evil.html");
        let real_png = external.join("ok.png");
        std::fs::write(&ssh_key, VALID_PNG).unwrap();
        std::fs::write(&env_file, VALID_PNG).unwrap();
        std::fs::write(&fake_png, b"<html><script>alert(1)</script></html>").unwrap();
        std::fs::write(&html_file, b"<html>hi</html>").unwrap();
        std::fs::write(&real_png, VALID_PNG).unwrap();

        // Symlink inside repo targeting `.ssh` secret.
        let link_to_ssh = repo.join("innocent.png");
        std::os::unix::fs::symlink(&ssh_key, &link_to_ssh).unwrap();

        let (_store, assets, tid) = make_service(&base);
        let cwd = repo.to_str().unwrap();

        for secret_req in [
            ssh_key.to_str().unwrap(),
            ssh_dir.join("missing.png").to_str().unwrap(),
            env_file.to_str().unwrap(),
            "innocent.png",
            "/etc/shadow",
        ] {
            assert_eq!(
                assets
                    .mint_workspace_asset(cwd, secret_req, Some(&tid))
                    .unwrap_err(),
                FileFailure::SensitivePathBlocked,
                "secret must be blocked: {secret_req}"
            );
        }

        // Host internal secrets (`card.json`, `secrets/`) must be blocked.
        let internal_card = base.join("goat2-data/threads/thr-host-media/card.json");
        assert!(
            assets
                .mint_workspace_asset(cwd, internal_card.to_str().unwrap(), Some(&tid))
                .is_err()
        );

        // Fake PNG and HTML must be refused.
        assert!(
            assets
                .mint_workspace_asset(cwd, fake_png.to_str().unwrap(), Some(&tid))
                .is_err()
        );
        assert!(
            assets
                .mint_workspace_asset(cwd, html_file.to_str().unwrap(), Some(&tid))
                .is_err()
        );

        // TOCTOU inode swap: mint `real_png`, then atomically replace it with a different file
        // (different inode) — serve MUST fail with NotFound!
        let minted = assets
            .mint_workspace_asset(cwd, real_png.to_str().unwrap(), Some(&tid))
            .unwrap();
        let token = minted.relative_url.split('/').nth(3).unwrap();
        assert!(assets.serve(token).is_ok());

        let replacement = external.join("replacement.png");
        std::fs::write(&replacement, VALID_PNG).unwrap();
        std::fs::rename(&replacement, &real_png).unwrap();
        assert_eq!(assets.serve(token).unwrap_err(), AssetError::NotFound);
    }

    /// #6025: a local image that cannot show names why on the wire (`reason` = [FileFailure::tag]),
    /// so a missing file, a GOAT-internal path, an empty or mislabeled file and an oversized one
    /// read differently in the chat instead of all saying the path is restricted.
    #[test]
    fn host_media_refusals_name_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let repo = base.join("repo");
        let external = base.join("external");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        let html_as_png = external.join("page.png");
        let empty_png = external.join("empty.png");
        let huge_png = external.join("huge.png");
        let plain_text = external.join("notes.txt");
        std::fs::write(&html_as_png, b"<html><body>not an image</body></html>").unwrap();
        std::fs::write(&empty_png, b"").unwrap();
        std::fs::write(&huge_png, VALID_PNG).unwrap();
        // Sparse: one byte over the limit without writing 64 MiB.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&huge_png)
            .unwrap()
            .set_len(MAX_WORKSPACE_FILE + 1)
            .unwrap();
        std::fs::write(&plain_text, b"hello\n").unwrap();

        let (_store, assets, tid) = make_service(&base);
        let cwd = repo.to_str().unwrap();
        let internal_card = base.join("goat2-data/threads/thr-host-media/card.json");
        let cases = [
            (external.join("missing.png"), "deleted_on_disk"),
            (internal_card, "workspace_path_outside_root"),
            (html_as_png, "unsupported_media"),
            (empty_png, "unsupported_media"),
            // Not a media extension: the refusal a thread-named download also keeps.
            (plain_text, "workspace_path_outside_root"),
            (huge_png, "too_large"),
        ];
        for (path, want) in &cases {
            let req = path.to_str().unwrap();
            let workspace = assets
                .mint_workspace_asset(cwd, req, Some(&tid))
                .expect_err(req);
            assert_eq!(workspace.tag(), *want, "mint_workspace_asset {req}");
            let media = assets
                .mint_host_media_file(cwd, req, Some(&tid))
                .expect_err(req);
            assert_eq!(media.tag(), *want, "mint_host_media_file {req}");
            assert_eq!(
                workspace.to_command_error().reason,
                *want,
                "wire reason {req}"
            );
        }
    }
}

mod windows_path_tests {
    use super::super::path_within_windows_root;
    use std::path::Path;

    #[test]
    fn windows_root_boundary_and_verbatim_prefix_matching() {
        assert!(path_within_windows_root(
            Path::new(r"\\server\share\docs\shot.png"),
            Path::new(r"\\?\UNC\server\share"),
        ));
        assert!(path_within_windows_root(
            Path::new(r"\\?\UNC\SERVER\Share\docs\shot.png"),
            Path::new(r"\\server\share\"),
        ));
        assert!(path_within_windows_root(
            Path::new(r"\\server\share"),
            Path::new(r"\\?\UNC\server\share"),
        ));
        // Component boundary: `\\server\share` MUST NOT match `\\server\share2\secret.png`!
        assert!(!path_within_windows_root(
            Path::new(r"\\server\share2\secret.png"),
            Path::new(r"\\server\share"),
        ));
        assert!(!path_within_windows_root(
            Path::new(r"\\?\UNC\server\share2\secret.png"),
            Path::new(r"\\?\UNC\server\share"),
        ));
        assert!(path_within_windows_root(
            Path::new(r"C:\Repo\img.png"),
            Path::new(r"\\?\c:\repo"),
        ));
        assert!(!path_within_windows_root(
            Path::new(r"C:\Repo2\img.png"),
            Path::new(r"\\?\c:\repo"),
        ));
    }
}
