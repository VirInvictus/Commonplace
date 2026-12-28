//! The bundled page typeface. Source Serif 4 ships inside the binary
//! and is registered with fontconfig for this process only, so the
//! page looks the same on every machine and nothing is installed.

use std::ffi::{CString, c_char, c_int, c_void};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use gtk4::glib;

/// The family name both files carry.
pub const SERIF: &str = "Source Serif 4 Variable";

pub const ROMAN: &[u8] = include_bytes!("../assets/fonts/SourceSerif4Variable-Roman.ttf");
pub const ITALIC: &[u8] = include_bytes!("../assets/fonts/SourceSerif4Variable-Italic.ttf");

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
}

/// Register the bundled faces. Call before GTK initializes: Pango
/// reads the font set once, when its font map first loads. A failure
/// falls back to the system serif and is only worth a warning.
pub fn install() {
    let folder = glib::user_cache_dir().join("commonplace").join("fonts");
    for (name, bytes) in [
        ("SourceSerif4Variable-Roman.ttf", ROMAN),
        ("SourceSerif4Variable-Italic.ttf", ITALIC),
    ] {
        if let Err(error) = register(&folder, name, bytes) {
            eprintln!("commonplace: page typeface: {error}");
        }
    }
}

fn register(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = folder.join(name);
    if fs::read(&path).map_or(true, |found| found != bytes) {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        // Another instance may be reading the old file, so swap it.
        let staged = folder.join(format!(".{name}.{}", std::process::id()));
        fs::write(&staged, bytes)
            .and_then(|()| fs::rename(&staged, &path))
            .map_err(|error| error.to_string())?;
    }
    let file = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    // SAFETY: a null config means the current one, and fontconfig
    // copies the path before returning.
    let added = unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), file.as_ptr()) };
    if added == 0 {
        return Err(format!("fontconfig refused {}", path.display()));
    }
    Ok(())
}
