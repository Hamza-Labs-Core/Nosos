// SPDX-License-Identifier: MPL-2.0
use slint::ComponentHandle;
use std::{fs::File, io::Read};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: nosos <document.docx|document.odt>")?;
    let mut bytes = vec![];
    File::open(path)?
        .take((32 << 20) + 1)
        .read_to_end(&mut bytes)?;
    let result = std::thread::spawn(move || nosos_slint::Session::open(&bytes))
        .join()
        .map_err(|_| "document worker failed")?;
    let win = match result {
        Ok(session) => nosos_slint::window(session)?,
        Err(e) => {
            let w = nosos_slint::ViewerWindow::new()?;
            w.set_error_text(e.into());
            w
        }
    };
    win.on_link(|url| println!("Link selected: {url:?}"));
    win.run()?;
    Ok(())
}
