// SPDX-License-Identifier: MPL-2.0
//! Synthetic MS-CFB file shared by the importer, keyboard and fuzz tests.
const END: u32 = 0xffff_fffe;
const FREE: u32 = 0xffff_ffff;
pub const DOC: usize = 3 * 512;
pub const TABLE: usize = DOC + 4096;
fn short(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes())
}
fn long(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes())
}
fn entry(b: &mut [u8], name: &str, start: u32, len: u32) {
    for (i, c) in name.encode_utf16().enumerate() {
        short(b, i * 2, c)
    }
    short(b, 64, (name.len() * 2 + 2) as u16);
    b[66] = 2;
    b[67] = 1;
    for at in [68, 72, 76] {
        long(b, at, FREE)
    }
    long(b, 116, start);
    long(b, 120, len);
}
fn part(doc: &mut [u8], index: usize, start: u32, len: u32) {
    long(doc, 154 + index * 8, start);
    long(doc, 158 + index * 8, len)
}
pub fn sample() -> Vec<u8> {
    let mut b = vec![0; 21 * 512];
    b[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
    for (i, v) in [(24, 62), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
        short(&mut b, i, v)
    }
    b[76..1024].fill(255);
    for (i, v) in [
        (44, 1),
        (48, 1),
        (56, 4096),
        (60, 18),
        (64, 1),
        (68, END),
        (76, 0),
    ] {
        long(&mut b, i, v)
    }
    // FAT, directory, WordDocument, 1Table, miniFAT, root mini stream.
    for id in 0..20 {
        long(
            &mut b,
            512 + id * 4,
            match id {
                0 => 0xffff_fffd,
                1 | 9 | 17 | 18 | 19 => END,
                _ => id as u32 + 1,
            },
        );
    }
    let dir = &mut b[1024..1536];
    entry(dir, "Root Entry", 19, 192);
    dir[66] = 5;
    long(dir, 76, 2);
    entry(&mut dir[128..], "WordDocument", 2, 4096);
    entry(&mut dir[256..], "1Table", 10, 4096);
    long(dir, 256 + 68, 3);
    long(dir, 256 + 72, 1);
    entry(&mut dir[384..], "Data", 0, 192);
    let mini = &mut b[19 * 512..20 * 512];
    mini.fill(255);
    long(mini, 0, 1);
    long(mini, 4, 2);
    long(mini, 8, END);
    let pic = &mut b[20 * 512..];
    let png: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4,
        0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5,
        1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    long(pic, 0, 93 + png.len() as u32);
    short(pic, 4, 68);
    short(pic, 28, 480);
    short(pic, 30, 480);
    short(pic, 68, 0x6e00);
    short(pic, 70, 0xf01e);
    long(pic, 72, 17 + png.len() as u32);
    pic[93..93 + png.len()].copy_from_slice(png);

    let (head, t) = b.split_at_mut(TABLE);
    let d = &mut head[DOC..];
    for (at, v) in [
        (0, 0xa5ec),
        (2, 0xc1),
        (6, 0x401),
        (10, 0x204),
        (32, 14),
        (62, 22),
        (152, 93),
    ] {
        short(d, at, v)
    }
    // First piece is CP1256 "سلام", second is UTF-16LE with a surrogate pair.
    d[1024..1029].copy_from_slice(b"\xd3\xe1\xc7\xe3\r");
    let body = "عربي 😀 & <>\x01\x02\rA\x07B\x07\x07\r";
    let foot = "\x02Note\r";
    let header = "Title\r\r";
    let len = |s: &str| s.encode_utf16().count() as u32;
    let main = 5 + len(body);
    long(d, 76, main);
    long(d, 80, len(foot));
    long(d, 84, len(header));
    let all = format!("{body}{foot}{header}\r");
    for (i, c) in all.encode_utf16().enumerate() {
        short(d, 1100 + 2 * i, c)
    }
    part(d, 33, 0, 33);
    t[0] = 2;
    long(t, 1, 28);
    long(t, 9, 5);
    long(t, 13, 5 + len(&all));
    long(t, 19, 0x4000_0800);
    long(t, 27, 1100);
    part(d, 2, 40, 10);
    long(t, 40, 5 + len("عربي 😀 & <>\x01"));
    long(t, 44, main + 1);
    part(d, 3, 52, 12);
    long(t, 56, len(foot));
    long(t, 60, len(foot) + 1);
    part(d, 11, 64, 56);
    for i in 8..14 {
        long(t, 64 + 4 * i, len(header))
    }
    // CHPX and PAPX pages, including a list item and a mirrored two-cell row.
    for (idx, at, page) in [(12, 128, 4), (13, 144, 5)] {
        part(d, idx, at, 12);
        long(t, at as usize, 1024);
        long(t, at as usize + 4, 1500);
        long(t, at as usize + 8, page);
    }
    let ch = &mut d[2048..2560];
    long(ch, 0, 1024);
    long(ch, 4, 1500);
    ch[8] = 100;
    ch[511] = 1;
    ch[200..210].copy_from_slice(&[9, 0x35, 8, 1, 3, 0x6a, 0, 0, 0, 0]);
    let pa = &mut d[2560..3072];
    let row = 1100 + 2 * len("عربي 😀 & <>\x01\x02\rA\x07B\x07");
    for (i, fc) in [1024, 1029, row, row + 2, 1500].into_iter().enumerate() {
        long(pa, i * 4, fc)
    }
    pa[511] = 4;
    pa[20] = 100;
    pa[46] = 120;
    pa[200..210].copy_from_slice(&[5, 0, 0, 0x41, 0x24, 1, 0x0b, 0x46, 1, 0]);
    pa[240..250].copy_from_slice(&[5, 0, 0, 0x17, 0x24, 1, 0x0b, 0x56, 1, 0]);
    b
}
