//! Pictures in what an app answers an agent. A model sees a picture only as an image of the answer. As base64 in the text
//! it is a row of letters that crowds out the rest.

use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use crate::core::tool_images::decode_bounded_base64;
use crate::screen::app_port::AppImage;
use crate::screen::image_ingest::{ImageDetail, IngestOptions, ingest};
use crate::util::new_id;

/// As many as a code cell hands back.
const MOST: usize = 6;
/// What the composer makes pictures fit as well. Claude refuses long sides once a request holds more than 20 pictures, and
/// those of earlier turns count, so one of them would end the thread.
const LONG_EDGE: u32 = 2000;
/// The least that Claude takes for one picture, on Amazon Bedrock, is 5 MB of base64. That is a third more than the bytes.
const MAX_SENT_BYTES: usize = 3_700_000;

const UNREADABLE: &str = "Only a PNG or JPEG of up to 10 MB and 64 megapixels can be shown here.";
const TOO_LARGE: &str = "Too large for a model. Ask the app for a smaller picture.";
const TOO_MANY: &str = "One answer shows up to 6 pictures. Ask for the others in another call.";

/// A large picture takes hundreds of megabytes while it is read, so only one is read at a time.
static READING: Mutex<()> = Mutex::new(());

/// Takes the pictures out of `answer` and leaves a line about each in its place, in the same order. A picture is a value
/// that is a data URL, or base64 beside its `mimeType` as in the blocks of MCP. An SVG is no picture to a model and stays.
pub(super) fn take(answer: &mut Value) -> Vec<AppImage> {
    let mut taken = Vec::new();
    walk(answer, &mut taken);
    taken
}

fn walk(value: &mut Value, taken: &mut Vec<AppImage>) {
    if let Some(base64) = base64_of(value) {
        let line = attach(base64, taken);
        *value = line.unwrap_or_else(|why| json!({ "type": "image_omitted", "reason": why }));
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| walk(item, taken)),
        Value::Object(fields) => fields.values_mut().for_each(|field| walk(field, taken)),
        _ => {}
    }
}

fn base64_of(value: &Value) -> Option<&str> {
    let (kind, base64) = match value {
        Value::String(url) => url.strip_prefix("data:image/")?.split_once(";base64,")?,
        Value::Object(block) => {
            let data = block.get("data").or_else(|| block.get("blob"))?;
            let mime = block.get("mimeType")?.as_str()?;
            (mime.strip_prefix("image/")?, data.as_str()?)
        }
        _ => return None,
    };
    // A block can hold a whole data URL, which is then found in its own place.
    (!kind.starts_with("svg") && !base64.starts_with("data:")).then_some(base64)
}

fn attach(base64: &str, taken: &mut Vec<AppImage>) -> Result<Value, &'static str> {
    if taken.len() == MOST {
        return Err(TOO_MANY);
    }
    let options = IngestOptions {
        detail: ImageDetail::High,
        max_edge: Some(LONG_EDGE),
        ..IngestOptions::default()
    };
    let bytes = decode_bounded_base64(base64).ok_or(UNREADABLE)?;
    let picture = {
        let _alone = READING.lock().unwrap_or_else(PoisonError::into_inner);
        ingest(&bytes, &options).map_err(|_| UNREADABLE)?
    };
    if picture.bytes.len() > MAX_SENT_BYTES {
        return Err(TOO_LARGE);
    }
    let image_ref = new_id("app-picture");
    let mut line = json!({
        "type": "image", "imageRef": image_ref, "mimeType": picture.mime_type,
        "width": picture.width, "height": picture.height,
    });
    let original = (picture.source_width, picture.source_height);
    if original != (picture.width, picture.height) {
        line["originalWidth"] = json!(original.0);
        line["originalHeight"] = json!(original.1);
    }
    taken.push(AppImage {
        image_ref,
        mime_type: picture.mime_type,
        bytes: picture.bytes,
    });
    Ok(line)
}

#[cfg(test)]
#[path = "pictures_tests.rs"]
mod tests;
