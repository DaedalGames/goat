use super::*;

/// Refuses calls before the end of the handshake, as servers of the Python SDK do.
const PROGRAM: &str = r#"ready=no
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":"\([^"]*\)".*/\1/')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":"%s","result":{}}\n' "$id";;
    *'"method":"notifications/initialized"'*) ready=yes;;
    *) case "$line" in *'"name":"slow"'*) sleep 1;; esac
       printf '{"jsonrpc":"2.0","id":"%s","result":{"pid":%s,"ready":"%s","leak":"%s"}}\n' "$id" "$$" "$ready" "$CARGO_MANIFEST_DIR";;
  esac
done
"#;

fn alive(pid: &Value) -> bool {
    let pid = pid.as_i64().unwrap() as i32;
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Started by the first call, shared by the next, gone after its idle time and started again by the call
/// after that. Once it is stopped, what was opened before can start nothing.
#[tokio::test]
async fn a_program_starts_with_the_first_call_and_ends_when_nobody_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("server.js"), PROGRAM).unwrap();
    assert!(
        std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
        "a variable to leak"
    );
    let sidecars = GoatAppSidecars::default();
    let folder = dir.path().to_path_buf();
    let spec = |bundle_id: &str| SidecarSpec {
        app_id: "sheets".into(),
        bundle_id: bundle_id.into(),
        command: "sh".into(),
        args: vec!["server.js".into()],
        idle_timeout: Duration::from_millis(300),
    };
    let unpack: Unpack = Arc::new(move || Ok(folder.clone()));
    let one = sidecars.open(spec("one"), unpack.clone()).await.unwrap();
    let call = |tool: &'static str| one.call(tool, json!({}));

    let (first, slow) = tokio::join!(call("sum"), call("slow"));
    let (first, slow) = (first.unwrap(), slow.unwrap());
    assert_eq!(first, slow, "one program, alive for as long as a call runs");
    assert_eq!(
        (&first["ready"], &first["leak"]),
        (&json!("yes"), &json!(""))
    );
    let start = std::time::Instant::now();
    while alive(&first["pid"]) {
        assert!(start.elapsed() < Duration::from_secs(20), "it still runs");
        tokio::time::sleep(Duration::from_millis(20)).await; // discipline-allow: test-fixed-sleep bounded poll of a condition, never a fixed wait
    }

    let again = call("sum").await.unwrap();
    assert_ne!(first["pid"], again["pid"]);
    let two = sidecars.open(spec("two"), unpack).await.unwrap();
    assert!(
        !alive(&again["pid"]),
        "another bundle ends the program before it"
    );
    let other = two.call("sum", json!({})).await.unwrap();
    sidecars.stop("sheets").await;
    assert!(
        !alive(&other["pid"]),
        "stop returns once the program is gone"
    );
    let stopped = two.call("sum", json!({})).await;
    assert!(
        matches!(stopped, Err(SidecarError::Unavailable(_))),
        "{stopped:?}"
    );
}
