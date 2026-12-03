//! File modes shared by the places that create private files, and
//! bounded reads of files a repository controls.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Reads the regular file at `path` (a link is followed), at most `max`
/// bytes and one more, so that the caller can tell a longer file. A FIFO,
/// a device or a directory is refused before it is opened: a repository
/// could make it block or never end (RFC 0048).
pub fn read_regular(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    fs::File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// [`read_regular`] as text: an error if it is longer than `max` bytes or
/// not UTF-8.
pub fn read_regular_text(path: &Path, max: usize) -> io::Result<String> {
    let bytes = read_regular(path, max)?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("larger than {} KiB", max / 1024),
        ));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
}

/// Sets the mode of `path` to `mode` (`0o700` for a directory, `0o600`
/// for a file) unless it already is.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    if fs::metadata(path)?.permissions().mode() & 0o777 != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_bounded_regular_files() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f");
        fs::write(&file, "abcd").unwrap();
        assert_eq!(read_regular_text(&file, 4).unwrap(), "abcd");
        assert_eq!(read_regular(&file, 2).unwrap(), b"abc");
        let long = read_regular_text(&file, 3).unwrap_err();
        assert!(long.to_string().contains("larger than"), "{long}");
        // A link to a device that never ends, a FIFO, a directory: refused
        // without reading.
        let zero = tmp.path().join("zero");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        let fifo = tmp.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        for path in [zero.as_path(), tmp.path()] {
            let e = read_regular(path, 1024).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{}", path.display());
        }
        if made.is_ok_and(|s| s.success()) {
            let e = read_regular(&fifo, 1024).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        } else {
            eprintln!("skipped the FIFO case: mkfifo is not available");
        }
        let missing = read_regular(&tmp.path().join("none"), 1).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(read_regular_text(&file, 10).is_err());
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn sets_the_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        set_mode(&file, 0o600).unwrap();
        assert_eq!(mode(&file), 0o600);
        set_mode(&file, 0o600).unwrap();
        assert_eq!(mode(&file), 0o600);
        assert!(set_mode(&tmp.path().join("missing"), 0o600).is_err());
    }
}
