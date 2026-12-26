use super::*;

/// What a browser answers for a picture of width x height with this many pixels per CSS pixel.
fn capture(width: u32, height: u32, dpr: f64) -> Value {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    json!({
        "base64": base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
        "pixelWidth": width, "pixelHeight": height,
        "cssWidth": f64::from(width) / dpr, "cssHeight": f64::from(height) / dpr, "dpr": dpr,
    })
}

fn stored(value: &Value, args: Value) -> Value {
    let options = parse_shot(&args).unwrap();
    store_screenshot_image(
        value,
        &Mutex::new(Vec::new()),
        8 * 1024 * 1024,
        "obs".into(),
        1,
        &options,
    )
    .unwrap()
    .meta
}

#[test]
fn dpr_is_that_of_the_picture_the_cell_gets() {
    for (capture, args) in [
        (capture(2880, 1800, 2.0), json!({})),
        (capture(2880, 1800, 2.0), json!({"scale": 0.5})),
        (capture(800, 600, 1.0), json!({"scale": 0.25})),
        (capture(800, 600, 1.0), json!({})),
    ] {
        let meta = stored(&capture, args.clone());
        let number = |key: &str| meta[key].as_f64().unwrap();
        let delivered = number("width") / number("cssWidth");
        assert!((number("dpr") - delivered).abs() < 0.002, "{args}: {meta}");
        assert_eq!(meta["dpr"], meta["scale"], "{args}: {meta}");
    }
    // The browser window went to a screen with another ratio between two captures: nothing is remembered.
    for dpr in [2.0, 1.0, 1.5] {
        assert_eq!(stored(&capture(600, 300, dpr), json!({}))["dpr"], dpr);
    }
}
