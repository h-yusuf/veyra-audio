//! Original app icon, drawn with AppKit and exported as an .iconset
//! (`veyra-audio --write-iconset <dir>`; the package script makes the .icns).

use objc2::AnyThread;
use objc2_app_kit::{NSBezierPath, NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSGradient, NSGraphicsContext, NSLineCapStyle, NSLineJoinStyle};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::path::Path;

fn r(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// Dark rounded body, five equalizer faders, a green response curve.
fn draw(s: f64) {
    let k = s / 1024.0;
    let body = r(100.0 * k, 100.0 * k, 824.0 * k, 824.0 * k);
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(body, 185.0 * k, 185.0 * k);
    let top = NSColor::colorWithSRGBRed_green_blue_alpha(0.17, 0.19, 0.23, 1.0);
    let bottom = NSColor::colorWithSRGBRed_green_blue_alpha(0.07, 0.08, 0.10, 1.0);
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &top, &bottom) {
        g.drawInBezierPath_angle(&path, -90.0);
    }
    NSColor::colorWithWhite_alpha(1.0, 0.10).setStroke();
    path.setLineWidth(4.0 * k);
    path.stroke();

    // Faders: track + knob.
    let knobs = [0.70, 0.82, 0.58, 0.40, 0.55];
    for (i, h) in knobs.iter().enumerate() {
        let x = (262.0 + i as f64 * 110.0) * k;
        let track = r(x - 9.0 * k, 250.0 * k, 18.0 * k, 520.0 * k);
        NSColor::colorWithWhite_alpha(1.0, 0.16).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track, 9.0 * k, 9.0 * k).fill();
        let ky = 250.0 * k + 520.0 * k * h;
        let knob = r(x - 38.0 * k, ky - 24.0 * k, 76.0 * k, 48.0 * k);
        NSColor::colorWithWhite_alpha(1.0, 0.94).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(knob, 18.0 * k, 18.0 * k).fill();
    }
    // Response curve through the knobs, in the active-processing green.
    let line = NSBezierPath::bezierPath();
    for (i, h) in knobs.iter().enumerate() {
        let p = NSPoint::new((262.0 + i as f64 * 110.0) * k, 250.0 * k + 520.0 * k * h);
        if i == 0 {
            line.moveToPoint(p)
        } else {
            let prev = NSPoint::new((262.0 + (i - 1) as f64 * 110.0) * k, 250.0 * k + 520.0 * k * knobs[i - 1]);
            let cx = (prev.x + p.x) / 2.0;
            line.curveToPoint_controlPoint1_controlPoint2(p, NSPoint::new(cx, prev.y), NSPoint::new(cx, p.y));
        }
    }
    NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.84, 0.45, 1.0).setStroke();
    line.setLineWidth(22.0 * k);
    line.setLineCapStyle(NSLineCapStyle::Round);
    line.setLineJoinStyle(NSLineJoinStyle::Round);
    line.stroke();
}

fn render(px: usize, out: &Path) {
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px as isize,
            px as isize,
            8,
            4,
            true,
            false,
            &NSString::from_str("NSCalibratedRGBColorSpace"),
            0,
            0,
        )
    }
    .expect("bitmap");
    let Some(ctx) = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep) else { return };
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));
    draw(px as f64);
    ctx.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    if let Some(data) = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) } {
        let _ = std::fs::write(out, data.to_vec());
    }
}

pub fn write_iconset(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    for base in [16usize, 32, 128, 256, 512] {
        render(base, &dir.join(format!("icon_{base}x{base}.png")));
        render(base * 2, &dir.join(format!("icon_{base}x{base}@2x.png")));
    }
}
