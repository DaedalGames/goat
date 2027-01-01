// discipline-allow: test-no-duplicate-sibling-file runtime_install_tests.rs is at its line cap and shares this harness
use super::*;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// With LOGGED set, a limit in a script is over when the log has that many lines. So nothing here depends on how fast the programs
/// start. Without it a second is a second.
fn limits_by_log(m: &Machine) -> String {
    let sleep = fixture_tools(&m.root).join("sleep");
    std::fs::remove_file(&sleep).unwrap();
    let real = "[ \"$1\" = 1 ] && [ -n \"$LOGGED\" ] || exec /bin/sleep \"$1\"";
    let logged = format!("[ $(wc -l <'{}') -ge \"$LOGGED\" ]", m.log.display());
    exe(
        &sleep,
        &format!("#!/bin/sh\n{real}\nuntil {logged}; do /bin/sleep 0.1; done\n"),
    );
    format!("{}:/usr/bin:/bin", sleep.parent().unwrap().display())
}

/// Writes a program that never says its version and has a child, which stays as well. `first` comes first in both. Each adds a line
/// to the log when it runs, and the message comes when both are gone.
fn stuck(m: &Machine, program: &Path, first: &str) -> Receiver<()> {
    let (log, pipe) = (m.log.display(), program.with_extension("pipe"));
    let runs = format!("exec 3>\"{}\"; echo runs >>\"{log}\"", pipe.display());
    let stay = format!("{first}; {runs}; for i in 1 2 3 4 5 6 7 8 9; do /bin/sleep 9; done");
    exe(program, &format!("#!/bin/sh\nsh -c '{stay}' &\n{stay}\n"));
    Command::new("mkfifo").arg(&pipe).output().unwrap();
    let (tell, told) = channel();
    std::thread::spawn(move || std::fs::read(pipe).map(|_| tell.send(())));
    told
}

fn until_gone(stuck: &Receiver<()>) {
    let gone = stuck.recv_timeout(Duration::from_secs(20));
    assert!(gone.is_ok(), "it still runs");
}

/// It costs nobody else's version, because the next ones are asked beside it. The probe asks it once although it is recorded and on
/// the PATH, and ends it with its child, also when they ignore SIGTERM. An npm that says nothing is ended too.
#[test]
fn a_program_that_never_says_its_version_is_ended_with_all_it_started() {
    let m = Machine::new();
    limits_by_log(&m);
    let (bin, log) = (m.home.join(".local/bin"), m.log.display());
    let polite = stuck(&m, &bin.join("codex"), ":");
    let deaf = stuck(&m, &bin.join("claude"), "trap \"\" TERM");
    // What agy says comes from grok, which is asked after it.
    let ask =
        format!("while [ $((n = n + 1)) -lt 200 ] && ! grep grok '{log}'; do /bin/sleep 0.1; done");
    exe(
        &bin.join("agy"),
        &format!("#!/bin/sh\n{ask}\necho agy >>'{log}'\n"),
    );
    exe(
        &bin.join("grok"),
        &format!("#!/bin/sh\necho grok 1.2.3 | tee -a '{log}'\n"),
    );
    let npm = m
        .npm_prefix("late", OPENCODEX_PACKAGE, "ocx", "2.0.0", None)
        .join("bin/npm");
    exe(
        &bin.join("npm"),
        &format!(
            "#!/bin/sh\n/bin/sleep 81; exec '{}' \"$@\"\n",
            npm.display()
        ),
    );
    m.record(&[&bin], &[("codex", &bin.join("codex"))]);
    let script = format!("LOGGED=6; export LOGGED\n{}", m.probe_text(60));
    assert!(script.contains("goat_ask \"$tmp\" \"$(goat_secs 10)\" \"$p\""));
    let rows = installs(&parse_probe(&m.run(&script).1));
    let said: Vec<_> = (rows
        .iter()
        .map(|r| (r.row.as_str(), r.no_version, r.version_text.as_str())))
    .collect();
    let (late, unsaid) = (NoVersion::Late, NoVersion::Unsaid);
    let (agy, grok) = (
        ("agy", unsaid, "grok 1.2.3"),
        ("grok", unsaid, "grok 1.2.3"),
    );
    assert_eq!(said, [("codex", late, ""), ("claude", late, ""), agy, grok]);
    until_gone(&polite);
    until_gone(&deaf);
    assert_eq!(m.log().lines().count(), 6, "{}", m.log());
}

/// A second check does not join one that does not end. On another machine a script ends itself with what it started, because nobody
/// does that there when the connection breaks, and it takes its folder along.
#[test]
fn a_version_check_waits_for_an_earlier_one_and_ends_without_its_connection() {
    let m = Machine::new();
    let path = limits_by_log(&m);
    let (bin, work) = (m.home.join(".local/bin"), m.root.join("work"));
    let stuck = stuck(&m, &bin.join("codex"), ":");
    m.record(&[&bin], &[]);
    let wrapped = |script: &str| ends_itself(script, Duration::from_secs(60));
    let mut first = Command::new("sh");
    first.args([
        "-c",
        &wrapped(&format!("'{}' --version", bin.join("codex").display())),
    ]);
    let mut first = first.env("PATH", &path).env("LOGGED", "3").spawn().unwrap();
    let started = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        m.log().lines().count() == 2
    });
    assert!(started, "{}", m.log());
    let made = format!("#!/bin/sh\nmkdir '{0}' && echo '{0}'\n", work.display());
    exe(&fixture_tools(&m.root).join("make"), &made);
    std::fs::rename(
        fixture_tools(&m.root).join("make"),
        fixture_tools(&m.root).join("mktemp"),
    )
    .unwrap();
    let second = m.run(&format!("PATH='{path}'\n{}", wrapped(&m.probe_text(60))));
    let found = row(&installs(&parse_probe(&second.1)), "codex").no_version;
    assert_eq!(
        (second.0, found, work.exists()),
        (0, NoVersion::Busy, false)
    );
    std::fs::write(&m.log, "runs\nruns\nthe time is over\n").unwrap();
    until_gone(&stuck);
    assert!(!first.wait().unwrap().success());
    assert_eq!(m.log().lines().count(), 3, "a second check was started");
}
