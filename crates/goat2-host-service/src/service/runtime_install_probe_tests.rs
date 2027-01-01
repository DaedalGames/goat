// discipline-allow: test-no-duplicate-sibling-file runtime_install_tests.rs is at its line cap and shares this harness
use super::*;
use std::io::Read;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// Writes a program that never says its version and has a child, which stays as well. `first` comes first in both. Each gives
/// one message when it starts, and the messages end when both are gone.
fn stuck(m: &Machine, program: &Path, first: &str) -> Receiver<()> {
    let (log, pipe) = (m.log.display(), program.with_extension("pipe"));
    let hold = format!("exec 3>\"{}\"; echo >&3", pipe.display());
    let stay = format!("{first}\n{hold}\nwhile :; do sleep 1; done");
    let asked = format!("[ \"$1\" = --version ] || exit 0\necho asked >>\"{log}\"");
    let script = format!("#!/bin/sh\n{asked}\nsh -c '{stay}' &\n{stay}\n");
    exe(program, &script);
    // Its first run, which macOS can hold up to check the new file, is not the one with a limit.
    assert!(Command::new(program).status().unwrap().success());
    Command::new("mkfifo").arg(&pipe).output().unwrap();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        let pipe = std::io::BufReader::new(std::fs::File::open(pipe).unwrap());
        pipe.bytes().for_each(|_| drop(tell.send(())));
    });
    told
}

/// Waits until a [stuck] program and its child are gone, after `more` messages.
fn until_gone(stuck: &Receiver<()>, more: usize) {
    let messages = std::iter::from_fn(|| stuck.recv_timeout(Duration::from_secs(10)).ok());
    assert_eq!(messages.count(), more);
    let end = stuck.try_recv();
    assert_eq!(end, Err(TryRecvError::Disconnected), "it still runs");
}

/// It costs nobody else's row. The probe ends it with its child, also when they ignore SIGTERM, and asks it once although it is
/// recorded and on the PATH.
#[test]
fn a_program_that_never_says_its_version_is_ended_with_all_it_started() {
    let m = Machine::new();
    let bin = m.home.join(".local/bin");
    let polite = stuck(&m, &bin.join("codex"), ":");
    let deaf = stuck(&m, &bin.join("claude"), "trap \"\" TERM");
    let grok = bin.join("grok");
    exe(&grok, &cli("grok", "1.2.3", &m.log));
    Command::new(grok).arg("--version").output().unwrap();
    m.record(&[&bin], &[("codex", &bin.join("codex"))]);
    let rows = installs(&parse_probe(&m.run(&m.probe_text(3)).1));
    let why = ["codex", "claude"].map(|name| row(&rows, name).no_version);
    assert_eq!(why, [NoVersion::Late; 2]);
    assert_eq!(row(&rows, "grok").version_text, "1.2.3");
    until_gone(&polite, 2);
    until_gone(&deaf, 2);
    assert_eq!(m.log(), "asked\nasked\n");
}

/// A second check does not join one that does not end. On another machine a script ends itself and what it started when the
/// connection breaks, because nobody reads it any more and nobody there ends it.
#[test]
fn a_version_check_waits_for_an_earlier_one_and_ends_without_its_connection() {
    let m = Machine::new();
    let bin = m.home.join(".local/bin");
    let stuck = stuck(&m, &bin.join("codex"), ":");
    m.record(&[&bin], &[]);
    let script = ends_itself(&m.probe_text(60), Duration::from_secs(6));
    let mut remote = Command::new("sh");
    remote.args(["-c", &script]).env("HOME", &m.home);
    remote.stdout(std::process::Stdio::piped());
    let mut remote = remote.spawn().unwrap();
    assert!((0..2).all(|_| stuck.recv_timeout(Duration::from_secs(10)).is_ok()));
    drop(remote.stdout.take());
    let second = installs(&parse_probe(&m.run(&m.probe_text(1)).1));
    assert_eq!(row(&second, "codex").no_version, NoVersion::Busy);
    until_gone(&stuck, 0);
    assert_eq!(m.log(), "asked\n", "a second check was started");
    assert!(!remote.wait().unwrap().success());
}
