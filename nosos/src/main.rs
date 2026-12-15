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
    let win = nosos_slint::window(nosos_slint::Session::open(&bytes)?)?;
    win.on_link(|url| println!("Link selected: {url:?}"));
    win.run()?;
    Ok(())
}
