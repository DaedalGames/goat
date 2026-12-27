//! wire_decode must accept, refuse and read exactly what the derives do: every fixture and a set of mutations go
//! through both paths.

use std::path::Path;

use goat2_contracts::wire_decode as wire;
use goat2_contracts::{ClientFrame, CommandValue, HostFrame};
use serde_json::{Value, json};

fn fixtures(root: &str) -> Vec<Value> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(root);
    let mut out = vec![];
    let mut dirs = vec![dir];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "json")
                && let Ok(value) = serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
            {
                out.push(value);
            }
        }
    }
    out
}

/// Replacements for one field: null, wrong types, and numbers at the integer and float edges.
fn edge_values() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(""),
        json!("x"),
        json!(0),
        json!(-1),
        json!(1.0),
        json!(1.5),
        json!(1e300),
        json!(u32::MAX as u64 + 1),
        json!(9_007_199_254_740_991u64),
        json!(9_007_199_254_740_992u64),
        json!(u64::MAX),
        json!(i64::MIN),
        json!([]),
        json!({}),
        json!([null]),
        json!({"unknownField": 1}),
    ]
}

/// Every copy of value with one object field, at any depth, replaced, removed or added.
fn mutations(value: &Value) -> Vec<Value> {
    fn paths(v: &Value, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        let children: Vec<(String, &Value)> = match v {
            Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::Array(a) => a
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => return,
        };
        for (k, child) in children {
            at.push(k.replace('~', "~0").replace('/', "~1"));
            out.push(at.clone());
            paths(child, at, out);
            at.pop();
        }
    }
    let mut all = vec![];
    paths(value, &mut vec![], &mut all);
    let mut out = vec![];
    for path in all {
        let pointer = format!("/{}", path.join("/"));
        for edge in edge_values() {
            let mut copy = value.clone();
            *copy.pointer_mut(&pointer).unwrap() = edge;
            out.push(copy);
        }
        let mut copy = value.clone();
        let parent = match pointer.rfind('/') {
            Some(0) | None => "",
            Some(i) => &pointer[..i],
        };
        if let Some(Value::Object(m)) = copy.pointer_mut(parent) {
            let key = path.last().unwrap().replace("~1", "/").replace("~0", "~");
            m.remove(&key);
            m.insert("unknownField".into(), json!({"a": [1]}));
            out.push(copy);
        }
    }
    out
}

/// Texts a Value cannot hold: duplicate keys, key order, trailing input, depth, array form.
fn odd_texts() -> Vec<String> {
    let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    let mut out = vec![];
    for kind in [
        "ping",
        "pong",
        "mesh_hello",
        "client_ping",
        "nope",
        "Ping",
        "",
    ] {
        for body in [
            r#""at":"t""#.to_owned(),
            r#""at":null"#.into(),
            r#""at":1"#.into(),
            r#""at":"t","at":"u""#.into(),
            r#""at":"t","extra":{"a":1}"#.into(),
            r#""at":"\ud83d\ude00\n""#.into(),
            r#""at":"\ud83d""#.into(),
            r#""x":1"#.into(),
            r#""at":"t","n":1e999"#.into(),
            r#""at":"t","n":123456789012345678901234567890"#.into(),
            format!(r#""at":"t","deep":{}"#, deep(100)),
            format!(r#""at":"t","deep":{}"#, deep(126)),
            format!(r#""at":"t","deep":{}"#, deep(127)),
            format!(r#""at":"t","deep":{}"#, deep(200)),
        ] {
            out.push(format!(r#"{{"type":"{kind}",{body}}}"#));
            out.push(format!(r#"{{{body},"type":"{kind}"}}"#));
            out.push(format!(r#"{{"type":"{kind}",{body},"type":"{kind}"}}"#));
            out.push(format!(r#"{{"type":"{kind}",{body}}} x"#));
            out.push(format!(r#"  {{"type":"{kind}",{body}}}  "#));
        }
        out.push(format!(r#"["{kind}","t"]"#));
        out.push(format!(r#"["{kind}",{{"at":"t"}}]"#));
        out.push(format!(r#"["{kind}"]"#));
        out.push(format!(r#"{{"type":["{kind}"],"at":"t"}}"#));
    }
    out.extend(
        [
            "",
            "null",
            "1",
            "{}",
            "[]",
            "\"ping\"",
            "{\"type\":\"ping\",\"at\":\"t\"",
        ]
        .map(str::to_owned),
    );
    out
}

fn probe_texts(roots: &[&str]) -> Vec<String> {
    let mut out = odd_texts();
    for root in roots {
        for value in fixtures(root) {
            out.push(value.to_string());
        }
    }
    let hello = json!({"type":"mesh_hello","hello":{"protocolVersion":3,"minProtocolVersion":1,"capabilities":["a"],"hostVersion":"1"},"machine":{"nodeId":"n1","name":"m"}});
    let ping = json!({"type":"ping","at":"2026-12-27T00:00:00Z"});
    let pong = json!({"type":"pong","at":"2026-12-27T00:00:00Z"});
    for base in [hello, ping, pong] {
        out.push(base.to_string());
        out.extend(mutations(&base).iter().map(Value::to_string));
    }
    out
}

/// Named cases for the ping and mesh_hello probes: (name, text, whether it is that frame).
fn probe_cases() -> Vec<(&'static str, String, bool)> {
    const AT: &str = "2026-12-27T00:00:00Z";
    const HELLO: &str =
        r#"{"protocolVersion":3,"minProtocolVersion":1,"capabilities":["a"],"hostVersion":"1"}"#;
    const MACHINE: &str = r#"{"nodeId":"n1","name":"m"}"#;
    vec![
        ("ping", format!(r#"{{"type":"ping","at":"{AT}"}}"#), true),
        (
            "ping: extra fields",
            format!(r#"{{"type":"ping","at":"{AT}","x":1,"y":{{"at":null}}}}"#),
            true,
        ),
        (
            "ping: extra field twice",
            format!(r#"{{"type":"ping","x":1,"x":2,"at":"{AT}"}}"#),
            true,
        ),
        (
            "ping: at twice",
            format!(r#"{{"type":"ping","at":"{AT}","at":"{AT}"}}"#),
            false,
        ),
        (
            "ping: type twice",
            format!(r#"{{"type":"ping","type":"ping","at":"{AT}"}}"#),
            false,
        ),
        (
            "ping: two types",
            format!(r#"{{"type":"ping","at":"{AT}","type":"error"}}"#),
            false,
        ),
        ("ping: no at", r#"{"type":"ping"}"#.into(), false),
        (
            "ping: null at",
            r#"{"type":"ping","at":null}"#.into(),
            false,
        ),
        ("ping: number at", r#"{"type":"ping","at":1}"#.into(), false),
        (
            "ping: tag last",
            format!(r#"{{"at":"{AT}","type":"ping"}}"#),
            true,
        ),
        (
            "ping: tag between",
            format!(r#"{{"x":[1],"type":"ping","at":"{AT}"}}"#),
            true,
        ),
        ("ping: no tag", format!(r#"{{"at":"{AT}"}}"#), false),
        (
            "ping: null tag",
            format!(r#"{{"type":null,"at":"{AT}"}}"#),
            false,
        ),
        (
            "ping: cut short",
            format!(r#"{{"type":"ping","at":"{AT}""#),
            false,
        ),
        (
            "ping: trailing comma",
            format!(r#"{{"type":"ping","at":"{AT}",}}"#),
            false,
        ),
        (
            "ping: text after",
            format!(r#"{{"type":"ping","at":"{AT}"}}{{}}"#),
            false,
        ),
        (
            "ping: single quotes",
            format!("{{'type':'ping','at':'{AT}'}}"),
            false,
        ),
        (
            "other frame: valid",
            r#"{"type":"error","code":"c","message":"m"}"#.into(),
            false,
        ),
        (
            "other frame: with at",
            format!(r#"{{"type":"error","code":"c","message":"m","at":"{AT}"}}"#),
            false,
        ),
        (
            "other frame: broken",
            r#"{"type":"error","at":1}"#.into(),
            false,
        ),
        (
            "other frame: unknown type",
            format!(r#"{{"type":"from_a_newer_host","at":"{AT}"}}"#),
            false,
        ),
        (
            "other text: peer answer",
            r#"{"reqId":"r","ok":true,"value":{"Ok":{}}}"#.into(),
            false,
        ),
        ("not JSON", "ping".into(), false),
        ("empty", String::new(), false),
        (
            "hello",
            format!(r#"{{"type":"mesh_hello","hello":{HELLO},"machine":{MACHINE}}}"#),
            true,
        ),
        (
            "hello: extra fields",
            format!(r#"{{"type":"mesh_hello","x":1,"hello":{HELLO},"machine":{MACHINE},"y":[]}}"#),
            true,
        ),
        (
            "hello: hello twice",
            format!(
                r#"{{"type":"mesh_hello","hello":{HELLO},"hello":{HELLO},"machine":{MACHINE}}}"#
            ),
            false,
        ),
        (
            "hello: machine twice",
            format!(
                r#"{{"type":"mesh_hello","hello":{HELLO},"machine":{MACHINE},"machine":{MACHINE}}}"#
            ),
            false,
        ),
        (
            "hello: type twice",
            format!(
                r#"{{"type":"mesh_hello","type":"mesh_hello","hello":{HELLO},"machine":{MACHINE}}}"#
            ),
            false,
        ),
        (
            "hello: no hello",
            format!(r#"{{"type":"mesh_hello","machine":{MACHINE}}}"#),
            false,
        ),
        (
            "hello: null hello",
            format!(r#"{{"type":"mesh_hello","hello":null,"machine":{MACHINE}}}"#),
            false,
        ),
        (
            "hello: no machine",
            format!(r#"{{"type":"mesh_hello","hello":{HELLO}}}"#),
            false,
        ),
        (
            "hello: null machine",
            format!(r#"{{"type":"mesh_hello","hello":{HELLO},"machine":null}}"#),
            false,
        ),
        (
            "hello: tag last",
            format!(r#"{{"hello":{HELLO},"machine":{MACHINE},"type":"mesh_hello"}}"#),
            true,
        ),
        (
            "hello: cut short",
            format!(r#"{{"type":"mesh_hello","hello":{HELLO},"machine":{MACHINE}"#),
            false,
        ),
    ]
}

#[test]
fn ping_and_hello_probes_agree_with_the_whole_frame_on_named_cases() {
    for (name, text, is_frame) in probe_cases() {
        let (ping, hello) = match serde_json::from_str::<HostFrame>(&text) {
            Ok(HostFrame::Ping { at }) => (Some(at), None),
            Ok(HostFrame::MeshHello { hello, machine }) => (None, Some((hello, machine))),
            _ => (None, None),
        };
        assert_eq!(wire::host_ping_at(&text), ping, "{name}: {text}");
        assert_eq!(wire::mesh_hello(&text), hello, "{name}: {text}");
        assert_eq!(
            ping.is_some() || hello.is_some(),
            is_frame,
            "{name}: {text}"
        );
    }
}
#[test]
fn probes_answer_as_the_whole_frame_decoder() {
    let texts = probe_texts(&[
        "host_frame",
        "invalid/host_frame",
        "client_frame",
        "invalid/client_frame",
    ]);
    let (mut pings, mut hellos, mut pongs) = (0, 0, 0);
    for text in &texts {
        let host = serde_json::from_str::<HostFrame>(text);
        let ping = match &host {
            Ok(HostFrame::Ping { at }) => Some(at.clone()),
            _ => None,
        };
        let hello = match &host {
            Ok(HostFrame::MeshHello { hello, machine }) => Some((hello.clone(), machine.clone())),
            _ => None,
        };
        let pong = matches!(
            serde_json::from_str::<ClientFrame>(text),
            Ok(ClientFrame::Pong { .. })
        );
        assert_eq!(wire::host_ping_at(text), ping, "{text}");
        assert_eq!(wire::mesh_hello(text), hello, "{text}");
        assert_eq!(wire::is_client_pong(text), pong, "{text}");
        pings += ping.is_some() as u32;
        hellos += hello.is_some() as u32;
        pongs += pong as u32;
    }
    println!(
        "{} texts, {pings} pings, {hellos} hellos, {pongs} pongs",
        texts.len()
    );
    assert!(
        pings > 10 && hellos > 10 && pongs > 10,
        "the corpus must reach each probe"
    );
}

fn command_values() -> Vec<Value> {
    fixtures("host_frame")
        .into_iter()
        .chain(fixtures("invalid/host_frame"))
        .filter_map(|mut f| f.get_mut("value").map(Value::take))
        .filter(|v| !v.is_null())
        .collect()
}

/// Same answer through the frame decoder: the same value, or refused by both.
fn same_command_value(value: &Value, texts_differ: &mut u32) -> bool {
    let direct = serde_json::from_value::<CommandValue>(value.clone());
    let via = wire::command_value_via_frame(value.clone());
    match (&direct, &via) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{value}"),
        (Err(a), Err(b)) => *texts_differ += (a.to_string() != b.to_string()) as u32,
        _ => panic!("direct {direct:?}\nvia {via:?}\nfor {value}"),
    }
    direct.is_ok()
}

#[test]
fn command_value_via_frame_reads_what_the_direct_decoder_reads() {
    let (mut n, mut ok, mut texts) = (0u32, 0u32, 0u32);
    for value in command_values() {
        for v in std::iter::once(value.clone()).chain(mutations(&value)) {
            n += 1;
            ok += same_command_value(&v, &mut texts) as u32;
        }
    }
    for v in edge_values() {
        n += 1;
        ok += same_command_value(&v, &mut texts) as u32;
    }
    println!(
        "{n} values, {ok} accepted by both, {} refused by both, {texts} with another error text",
        n - ok
    );
}

/// Every CommandValue field with every fixture of every contract root as its value.
#[test]
fn command_value_via_frame_agrees_on_every_field_and_fixture() {
    let schema: Value =
        serde_json::from_str(&serde_json::to_string(&schemars::schema_for!(CommandValue)).unwrap())
            .unwrap();
    let fields: Vec<String> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let values = fixtures("");
    let (mut n, mut ok, mut texts) = (0u32, 0u32, 0u32);
    let mut reached = std::collections::BTreeSet::new();
    for field in &fields {
        for value in values.iter().chain(&edge_values()) {
            for v in [json!({ field: value }), json!({ field: [value] })] {
                n += 1;
                if same_command_value(&v, &mut texts) {
                    ok += 1;
                    reached.insert(field.clone());
                }
            }
        }
    }
    println!(
        "{} fields, {} with an accepted value, {n} values, {ok} accepted by both, {texts} with another error text",
        fields.len(),
        reached.len()
    );
}
