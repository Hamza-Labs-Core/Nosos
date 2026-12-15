// SPDX-License-Identifier: MPL-2.0
use nosos_slint::Session;
use std::io::{Cursor, Write};
#[test]
fn normalized_search() {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file("content.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        "<document-content><body><text><p>أَهـلا ١٢</p><p>ROOM</p><p>Room</p></text></body></document-content>"
            .as_bytes(),
    )
    .unwrap();
    let mut s = Session::open(&zip.finish().unwrap().into_inner()).unwrap();
    assert_eq!(s.find("اهلا 12"), Some(0));
    assert_eq!(s.selected(), "أَهـلا ١٢");
    assert_eq!(s.find("room"), Some(0));
    assert_eq!(s.match_count(), 2);
    assert_eq!(s.previous("ROOM"), Some(0));
    assert_eq!(s.selected(), "Room");
    assert_eq!(s.find("room"), Some(0));
    assert_eq!(s.highlights(0).len(), 1);
    let b = s.highlights(0)[0];
    s.select(0, b.x, b.y, true);
    s.select(0, b.x + b.w, b.y, false);
    assert_eq!(s.selected(), "ROOM");
}
