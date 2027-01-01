use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::*;
use crate::screen::image_ingest::ImageCodec;

/// 4 by 2 pixels.
const SMALL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAIAAADwyuo0AAAAEElEQVR42mMQqYiCIwZkDgBbWgcx1DvrswAAAABJRU5ErkJggg==";
/// 4096 by 2 pixels.
const WIDE: &str = "iVBORw0KGgoAAAANSUhEUgAAEAAAAAACCAIAAABX146FAAAAOElEQVR42u3QMQ0AAAgDsIlAHUqQj40dTaqgmVsAAAAAAAAAAAAAAKBcFAAAAAAAAAAAAAAAQL8HQe3BpaD1VpIAAAAASUVORK5CYII=";

fn block(data: &str) -> Value {
    json!({"type": "image", "mimeType": "image/png", "data": data})
}

fn jpeg() -> Vec<u8> {
    let as_jpeg = IngestOptions {
        codec: Some(ImageCodec::Jpeg),
        ..IngestOptions::default()
    };
    ingest(&STANDARD.decode(SMALL).unwrap(), &as_jpeg)
        .unwrap()
        .bytes
}

#[test]
fn pictures_leave_the_text_wherever_they_are_and_their_bytes_say_what_they_are() {
    let mut answer = json!({
        "content": [
            {"type": "text", "text": "Done"},
            block(&STANDARD.encode(jpeg())),
            {"type": "resource", "resource": {"uri": "app://hero", "mimeType": "image/png", "blob": WIDE}},
        ],
        "frame": {"mimeType": "image/png", "dataUrl": format!("data:image/png;base64,{SMALL}"), "width": 4},
        "more": {"mimeType": "image/png", "data": "https://example.com/hero.png"},
    });
    let taken = take(&mut answer);
    assert_eq!(taken[2].bytes, STANDARD.decode(SMALL).unwrap());
    let line = |n: usize, mime: &str, width: u32, height: u32| {
        assert_eq!(taken[n].mime_type, mime);
        json!({"type": "image", "imageRef": taken[n].image_ref, "mimeType": mime, "width": width, "height": height})
    };
    let mut smaller = line(1, "image/png", 2000, 1);
    smaller["originalWidth"] = json!(4096);
    smaller["originalHeight"] = json!(2);
    // Only the letters go. What stands beside them stays, and so does a link.
    let expected = json!({
        "content": [
            {"type": "text", "text": "Done"},
            {"type": "image", "mimeType": "image/png", "data": line(0, "image/jpeg", 4, 2)},
            {"type": "resource", "resource": {"uri": "app://hero", "mimeType": "image/png", "blob": smaller}},
        ],
        "frame": {"mimeType": "image/png", "dataUrl": line(2, "image/png", 4, 2), "width": 4},
        "more": {"mimeType": "image/png", "data": "https://example.com/hero.png"},
    });
    assert_eq!(answer, expected);
}

#[test]
fn an_agent_hears_why_a_picture_is_missing() {
    let mut heavy = jpeg();
    heavy.resize(MAX_SENT_BYTES + 1, 0);
    let svg = "data:image/svg+xml;base64,PHN2Zy8+";
    let mut answer = json!([
        {"mimeType": "image/png", "blob": STANDARD.encode("<script>")},
        "data:image/webp;base64,UklGRg==",
        format!("data:image/jpeg;base64,{}", STANDARD.encode(heavy)),
        svg,
    ]);
    assert!(take(&mut answer).is_empty());
    let why = |reason: &str| json!({"type": "image_omitted", "reason": reason});
    let expected = json!([
        {"mimeType": "image/png", "blob": why(UNREADABLE)},
        why(UNREADABLE),
        why(TOO_LARGE),
        svg,
    ]);
    assert_eq!(answer, expected);

    let mut many = json!(vec![block(SMALL); MOST + 1]);
    assert_eq!(take(&mut many).len(), MOST);
    assert_eq!(many[MOST]["data"], why(TOO_MANY));
}
