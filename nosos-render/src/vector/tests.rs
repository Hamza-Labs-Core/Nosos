// SPDX-License-Identifier: MPL-2.0
use super::*;

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn emf(records: &[u32]) -> Vec<u8> {
    let mut header = [0; 22];
    header[0] = 1;
    header[1] = 88;
    header[4] = 64;
    header[5] = 64;
    header[10] = 0x464d4520;
    header[11] = 0x10000;
    header[12] = (108 + 4 * records.len()) as u32;
    let mut file = words(&header);
    file.extend(words(records));
    file.extend(words(&[14, 20, 0, 0, 20]));
    file
}
fn wmf() -> Vec<u8> {
    let mut v = vec![
        1u16, 9, 0x300, 0, 0, 1, 8, 0, 0, 5, 0, 0x20c, 64, 64, 7, 0, 0x2fc, 0, 255, 0, 0, 4, 0,
        0x12d, 0, 7, 0, 0x41b, 56, 56, 8, 8, 3, 0, 0,
    ];
    v[3] = v.len() as u16;
    v.into_iter().flat_map(u16::to_le_bytes).collect()
}
fn plus() -> Vec<u8> {
    // EMR_COMMENT containing EMF+ Header, FillRects (inline red), EOF.
    let mut records = vec![
        70, 92, 80, 0x2b464d45, 0x4001, 28, 16, 0xdbc01001, 0, 96, 96, 0x8000400a, 36, 24,
        0xffff0000, 1,
    ];
    records.extend([8f32, 8., 48., 48.].map(f32::to_bits));
    records.extend([0x4002, 12, 0]);
    emf(&records)
}
fn picture(bytes: &[u8]) -> Pixmap {
    vector_picture(bytes, (64, 64), &mut 4096).unwrap()
}
#[test]
fn red_in_all_three_metafiles() {
    let drawing = emf(&[39, 24, 1, 0, 255, 0, 37, 12, 1, 43, 24, 8, 8, 56, 56]);
    for data in [drawing, wmf(), plus()] {
        let map = picture(&data);
        assert_eq!(map.pixel(32, 32).unwrap().red(), 255);
        assert_eq!(map.pixel(0, 0).unwrap().alpha(), 0);
    }
}
#[test]
fn transformed_clipped_gradient() {
    let map=picture(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
 <defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>
 <clipPath id="c"><rect width="40" height="64"/></clipPath></defs>
 <g clip-path="url(#c)"><path transform="translate(4 0)" d="M0 0H60V64H0Z" fill="url(#g)"/></g></svg>"##);
    assert_eq!(map.pixel(1, 32).unwrap().alpha(), 0);
    assert!(map.pixel(8, 32).unwrap().red() > map.pixel(35, 32).unwrap().red());
    assert_eq!(map.pixel(44, 32).unwrap().alpha(), 0);
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn arabic_text_and_tspan_leave_joined_ink() {
    let render = |text: &str| {
        picture(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><text x="1" y="40" font-family="Noto Naskh Arabic" font-size="24"><tspan>{text}</tspan></text></svg>"#).as_bytes())
    };
    let joined = render("\u{633}\u{644}\u{627}\u{645}");
    let separate = render("\u{633}\u{200c}\u{644}\u{200c}\u{627}\u{200c}\u{645}");
    assert!(joined.pixels().iter().any(|p| p.alpha() > 0));
    assert_ne!(joined.data(), separate.data());
}
#[test]
fn truncation_zero_lengths_and_mutated_offsets() {
    for data in [emf(&[43, 24, 0, 0, 64, 64]), wmf(), plus()] {
        for i in 0..data.len() {
            assert!(meta::read(&data[..i]).is_none());
            for value in [0, 0xff, 0x80] {
                let mut corrupt = data.clone();
                corrupt[i] = value;
                let _ = vector_picture(&corrupt, (8, 8), &mut 64);
            }
        }
    }
    let mut saves = vec![];
    for _ in 0..33 {
        saves.extend([33, 8]);
    }
    assert!(meta::read(&emf(&saves)).is_none());
    assert!(meta::read(&emf(&[43, 0])).is_none());
    assert!(meta::read(&emf(&[3, 28, 0, 0, 1, 1, u32::MAX])).is_none());
}
#[test]
fn no_recursive_or_oversized_scenes() {
    for input in [
        "<svg><use href='#a' id='a'/></svg>".to_owned(),
        "<!DOCTYPE svg [<!ENTITY x 'abc'>]><svg>&x;</svg>".to_owned(),
        format!("<svg>{}{}</svg>", "<g>".repeat(100), "</g>".repeat(100)),
        "<svg><filter/></svg>".to_owned(),
    ] {
        assert!(vector_picture(input.as_bytes(), (64, 64), &mut 4096).is_err())
    }
    let mut budget = u64::MAX;
    assert!(vector_picture(b"<svg/>", (u32::MAX, 2), &mut budget).is_err());
    assert!(vector_picture(b"<svg/>", (64, 64), &mut 4095).is_err());
}

#[test]
fn stretch_dib_and_bitblt_have_the_same_blue_pixel() {
    for (kind, head, off) in [(81, 80, 48), (76, 100, 84)] {
        let mut v = vec![0u32; head / 4];
        v[0] = kind;
        v[1] = (head + 44) as u32;
        v[8] = 64;
        v[9] = 64;
        if kind == 81 {
            v[10] = 1;
            v[11] = 1;
            v[18] = 64;
            v[19] = 64
        }
        v[off / 4..off / 4 + 4].copy_from_slice(&[head as u32, 40, (head + 40) as u32, 4]);
        v.extend([40, 1, 1, 0x00180001, 0, 4, 0, 0, 0, 0, 255]);
        let map = picture(&emf(&v));
        assert_eq!(map.pixel(32, 32).unwrap().blue(), 255);
    }
}
#[test]
fn window_and_viewport_with_clip_and_saved_state() {
    let map = picture(&emf(&[
        17,
        12,
        8,
        9,
        16,
        128,
        128,
        11,
        16,
        64,
        64,
        33,
        8,
        30,
        24,
        0,
        0,
        64,
        128,
        39,
        24,
        1,
        0,
        255,
        0,
        37,
        12,
        1,
        43,
        24,
        0,
        0,
        128,
        128,
        34,
        12,
        u32::MAX,
    ]));
    assert_eq!(map.pixel(12, 32).unwrap().red(), 255);
    assert_eq!(map.pixel(52, 32).unwrap().alpha(), 0);
}
