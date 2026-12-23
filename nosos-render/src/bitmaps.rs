// SPDX-License-Identifier: MPL-2.0
//! Decoded pictures, kept from one drawing of a page to the next: a key typed
//! beside a photo does not decode the photo again.
use crate::{decode, OVER};
use nosos_core::Result;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use tiny_skia::Pixmap;

/// The most the kept pictures take, in bytes. Past it the one not used for
/// the longest time goes first.
const KEPT: usize = 64 << 20;

/// The last one used is at the end. A picture that is in no document any
/// more is dropped at the next look.
static BITMAPS: Mutex<Vec<(Weak<[u8]>, Arc<Pixmap>)>> = Mutex::new(vec![]);

fn size(map: &Pixmap) -> usize {
    map.data().len()
}

/// The picture, decoded now or before. It is charged the same either way, so
/// that a page is drawn the same the second time.
pub(crate) fn bitmap(data: &Arc<[u8]>, remaining: &mut u64) -> Result<Arc<Pixmap>> {
    let find = |kept: &mut Vec<(Weak<[u8]>, Arc<Pixmap>)>| {
        kept.retain(|(key, _)| key.strong_count() > 0);
        let at = kept
            .iter()
            .position(|(key, _)| std::ptr::addr_eq(key.as_ptr(), Arc::as_ptr(data)))?;
        let entry = kept.remove(at);
        let map = entry.1.clone();
        kept.push(entry);
        Some(map)
    };
    let lock = || BITMAPS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = find(&mut lock());
    if let Some(map) = known {
        let pixels = u64::from(map.width()) * u64::from(map.height());
        *remaining = remaining.checked_sub(pixels).ok_or(OVER)?;
        return Ok(map);
    }
    // Other pages may be drawn meanwhile.
    let map = Arc::new(decode(data, remaining)?);
    if size(&map) <= KEPT {
        let mut kept = lock();
        if find(&mut kept).is_none() {
            kept.push((Arc::downgrade(data), map.clone()));
        }
        let mut total: usize = kept.iter().map(|(_, map)| size(map)).sum();
        while total > KEPT {
            total -= size(&kept.remove(0).1)
        }
    }
    Ok(map)
}

#[test]
fn a_picture_is_decoded_once_and_let_go_with_its_document() {
    let png = Pixmap::new(300, 200).unwrap().encode_png().unwrap();
    let data: Arc<[u8]> = png.into();
    let mut budget = 200_000;
    let first = bitmap(&data, &mut budget).unwrap();
    assert_eq!(budget, 140_000);
    let again = bitmap(&data, &mut budget).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(budget, 80_000, "the second use costs the same");
    let mut little = 100;
    assert_eq!(bitmap(&data, &mut little).err(), Some(OVER));
    drop(data);
    // The next look clears it out.
    let other: Arc<[u8]> = Pixmap::new(1, 1).unwrap().encode_png().unwrap().into();
    bitmap(&other, &mut budget).unwrap();
    drop(again);
    assert_eq!(Arc::strong_count(&first), 1);
}
