//! How long the worst SVG filters and patterns a preview still draws take
//! (U08n): documents at (or just under) each cost cap of
//! `preview_svg::effect_cost`, rasterized at the largest raster
//! (`MAX_RASTER` px square), as the preview draws them on the UI thread.
//!
//! `cargo run --release -p claudius-prompts --example svg_effect_cost`
//! (from rust/app) prints each case's cost, whether it fits, and the
//! median of five draws.

use std::time::{Duration, Instant};

use claudius_prompts::preview_svg::{self, MAX_RASTER};

fn doc(body: &str) -> String {
    let s = MAX_RASTER;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"{s}\" height=\"{s}\" viewBox=\"0 0 {s} {s}\">{body}</svg>"
    )
}

fn main() {
    let s = MAX_RASTER;
    let full = format!("width=\"{s}\" height=\"{s}\"");
    let cases: Vec<(&str, String)> = vec![
        (
            "blur + offset, 1000 px box (default region: 1.44 Mpx)",
            doc(
                "<filter id=\"f\"><feGaussianBlur stdDeviation=\"200\"/><feOffset dx=\"9\"/></filter>\
                 <rect filter=\"url(#f)\" width=\"1000\" height=\"1000\" fill=\"#c96442\"/>",
            ),
        ),
        (
            "16 cheap primitives over 0.74 Mpx",
            doc(&format!(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\">{}</filter>\
                 <rect filter=\"url(#f)\" width=\"860\" height=\"860\" fill=\"#c96442\"/>",
                "<feOffset dx=\"1\"/>".repeat(16)
            )),
        ),
        (
            "specular lighting over 0.99 Mpx",
            doc(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feSpecularLighting specularExponent=\"20\">\
                 <fePointLight x=\"900\" y=\"900\" z=\"300\"/></feSpecularLighting></filter>\
                 <rect filter=\"url(#f)\" width=\"995\" height=\"995\"/>",
            ),
        ),
        (
            "turbulence, 1 octave over 0.74 Mpx",
            doc(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feTurbulence baseFrequency=\"0.01\" numOctaves=\"1\"/></filter>\
                 <rect filter=\"url(#f)\" width=\"860\" height=\"860\"/>",
            ),
        ),
        (
            "turbulence, 8 octaves over 0.16 Mpx",
            doc(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feTurbulence baseFrequency=\"0.01\" numOctaves=\"8\"/></filter>\
                 <rect filter=\"url(#f)\" width=\"404\" height=\"404\"/>",
            ),
        ),
        (
            "morphology radius 3 (36 px window) over 0.33 Mpx",
            doc(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feMorphology operator=\"dilate\" radius=\"3\"/></filter>\
                 <rect filter=\"url(#f)\" width=\"575\" height=\"575\" fill=\"#c96442\"/>",
            ),
        ),
        (
            "convolution 5x5 over 0.48 Mpx",
            doc(&format!(
                "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feConvolveMatrix order=\"5\" kernelMatrix=\"{}\"/></filter>\
                 <rect filter=\"url(#f)\" width=\"690\" height=\"690\" fill=\"#c96442\"/>",
                "1 ".repeat(25)
            )),
        ),
        (
            "32 drop shadows on small boxes",
            doc(&format!(
                "<filter id=\"f\"><feDropShadow dx=\"4\" dy=\"4\" stdDeviation=\"8\"/></filter>{}",
                (0..32)
                    .map(|i| format!(
                        "<rect filter=\"url(#f)\" x=\"{}\" y=\"{}\" width=\"155\" height=\"155\" fill=\"#c96442\"/>",
                        (i % 6) * 330,
                        (i / 6) * 330
                    ))
                    .collect::<String>()
            )),
        ),
        (
            "a 1400 px tile with 6 shapes, over the whole raster",
            doc(&format!(
                "<pattern id=\"p\" width=\"1400\" height=\"1400\" patternUnits=\"userSpaceOnUse\">{}</pattern>\
                 <rect fill=\"url(#p)\" {full}/>",
                (0..6)
                    .map(|i| format!("<circle cx=\"{}\" cy=\"700\" r=\"200\" fill=\"#c96442\"/>", 150 + i * 220))
                    .collect::<String>()
            )),
        ),
        (
            "256 tiles of 170 px (1 shape each), 256 shapes",
            doc(&format!(
                "<pattern id=\"p\" width=\"170\" height=\"170\" patternUnits=\"userSpaceOnUse\"><circle cx=\"85\" cy=\"85\" r=\"50\"/></pattern>{}",
                (0..256)
                    .map(|i| format!(
                        "<rect fill=\"url(#p)\" x=\"{}\" y=\"{}\" width=\"128\" height=\"128\"/>",
                        (i % 16) * 128,
                        (i / 16) * 128
                    ))
                    .collect::<String>()
            )),
        ),
        (
            "patterns nested 3 deep, 2 px tiles across the raster",
            doc(&format!(
                "<pattern id=\"a\" width=\"64\" height=\"64\" patternUnits=\"userSpaceOnUse\"><rect fill=\"url(#b)\" width=\"64\" height=\"64\"/></pattern>\
                 <pattern id=\"b\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><rect fill=\"url(#c)\" width=\"8\" height=\"8\"/></pattern>\
                 <pattern id=\"c\" width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\"><rect width=\"1\" height=\"1\"/></pattern>\
                 <rect fill=\"url(#a)\" {full}/>"
            )),
        ),
        (
            "over the caps (dropped): 99999 turbulence octaves over the raster",
            doc(&format!(
                "<filter id=\"f\"><feTurbulence numOctaves=\"99999\"/></filter><rect filter=\"url(#f)\" {full}/>"
            )),
        ),
        (
            "no effects: the same raster, one rect",
            doc(&format!("<rect {full} fill=\"#c96442\"/>")),
        ),
    ];
    for (name, d) in cases {
        let tree = usvg::Tree::from_data(d.as_bytes(), &preview_svg::options()).expect("parsed");
        let cost = preview_svg::effect_cost(&tree, resvg::tiny_skia::Transform::identity(), (s, s));
        let mut times: Vec<Duration> = (0..5)
            .map(|_| {
                let t = Instant::now();
                let r = preview_svg::rasterize(&d, s, s);
                let e = t.elapsed();
                assert!(r.is_some(), "{name}: drawn");
                e
            })
            .collect();
        times.sort();
        println!(
            "{:>8.1} ms  fits={}  filter_work={:.1}M  pattern_work={:.1}M  tiles={}  depth={}  {name}",
            times[2].as_secs_f64() * 1000.0,
            cost.fits(),
            cost.filter_work / 1e6,
            cost.pattern_work / 1e6,
            cost.tiles,
            cost.depth,
        );
    }
}
